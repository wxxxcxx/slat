# 用统一轴适配派生 Stack 与 Deck presentation

Status: Accepted design, 2026-10-25（第二次审查修订）。本文只确定设计与实现边界；尚未实现，也未经完整真机验收。它部分收窄 [ADR 0022](0022-columns-are-vertically-scrollable-content-surfaces.md) 对“稳定溢出 stack 仍以纵向滚动呈现”的假设，但不删除其 Stack 内容面、offset 或焦点连续性模型。

## Context

宽度和高度目前都能观察原生最小/最大尺寸，也都会遇到三类不同事实：窗口能接受某个尺寸、布局允许的可用空间、以及写入后 macOS 实际读回的尺寸。把这些事实压成一个 `blocked`、`oversized` 或“无约束”布尔值，会混淆以下情况：

- 原生最小尺寸大于当前槽宽，但列仍可扩宽并由 strip 横向滚动；
- 原生最大尺寸小于可用空间，必须保留 Slack，不能为了填满而越过上限；
- 原生 `min > max`，这是矛盾约束，不是 oversized；
- 写入失败或读回不一致，这是 realization failure，不是尺寸分类；
- 一个 stack item 的多个 native tab/window 必须同时满足其当前有效的成员约束，且横纵轴应各自判断。

纵向 stack 还会遇到 ADR 0022 已描述的合法溢出：每个 item 都能单独放进 viewport，但多个 item 的有效高度之和超过 viewport。继续把它们排成超出 viewport 的 stack，会让离屏窗口在真实 macOS 上以不可靠的方式被钳制；已有现场记录只证明了当前测试环境中的负坐标限制，不能外推为所有 macOS 或所有原生写入路径的行为。需要一种不删除布局意图、也不假装窗口完整可见的 presentation 回退。

第二次审查还暴露了一个结构性风险：如果一个由 Deck 派生或重试产生的 frame 写回进入 intent alignment，Deck presentation 就会反过来改写作者布局；“列里存在 oversized item”和“当前 active item 不完整”也容易被压成同一个事实；而在约束未知或冲突时继续沿用已经溢出的 Stack，会让不安全的总状态继续提交。下面把纯分类、派生 presentation、提交门和 native 事务明确分层。

## Decision

### 1. 纯轴投影 `AxisFit`

`AxisFit` 只接收已解析、可信的数值，不读 ECS、AppKit 或 WindowServer，也不执行任何写入。横轴与纵轴使用同一个函数。实现边界是纯值计算，而不是“在 presentation system 里顺便算一下”。

每个成员在每个轴上的证据必须保留三种状态：

```text
NativeAxisEvidence =
  Unknown                         // 没有当前表面/incarnation 的可信答案
  KnownUnbounded                  // native 明确声明该轴无界
  Known { min: integer, max: integer }

MergedAxisEvidence = Unknown | KnownUnbounded | Known { min, max }
```

`Unknown` 不是 `KnownUnbounded`，也不是 `min=0, max=∞`。`KnownUnbounded` 是有效的外部事实，在内部等价于 slot 坐标中的 `[1, +∞)`；它只说明没有 native bound，不说明 viewport 或 authored requested size 无界。

成员合并按轴进行：

```text
if any member evidence is Unknown: item evidence = Unknown
else if all members are KnownUnbounded: item evidence = KnownUnbounded
else: item evidence = Known {
  min = max(all bounded member mins, 1),
  max = min(all bounded member maxes),
}
```

多个 native tab/window 构成一个 `StackItem` 时仍按这一规则整组合并；显式 `KnownUnbounded` 成员不施加边界，但不会吞掉另一个成员的 `Unknown`。若合并得到 `min > max`，该轴是 `Conflict`，不是 `Oversized`。

轴投影的输入固定为整数 slot 点：

```text
A = available
R = requested
(L, U) = the merged known interval

if A <= 0:                  Unknown
else if L > U:              Conflict
else if L > A:              Oversized
else if U < A:              Slack
else:                       Fill

effective =
  Conflict  => None
  Oversized => clamp(R, L, U)          // may exceed A
  Fill/Slack => clamp(R, L, min(U, A))
```

`KnownUnbounded` 等价于 `L=1, U=+∞`，因此通常得到 `Fill`，其 effective 为 `clamp(R, 1, A)`。判定顺序固定为 `Unknown` → `Conflict` → `Oversized` → `Slack` → `Fill`。四个 presentation 分类的含义是固定的：

| 状态 | 条件 | 含义 |
| --- | --- | --- |
| `Conflict` | 已知 `L > U` | 原生区间自身矛盾；不得提交猜测 frame，也不得降级成 oversized |
| `Oversized` | 已知 `L <= U` 且 `L > A` | 可用范围小于原生下限；这是唯一产生 oversized 的条件 |
| `Slack` | 已知 `L <= U`、`L <= A` 且 `U < A` | 原生上限小于可用范围；有效尺寸不得越过 `U`，剩余空间可以留空 |
| `Fill` | 已知 `L <= A <= U` | 可用范围落在可行原生区间内；并不要求实际窗口必须填满可用范围 |

`Fill` 是“可填区间”，不是“强制铺满”。Deck 会把可适配 item 的 `requested` 设为完整 viewport，因此 Deck 中只有原生 `max < available` 才会留下 Slack；Stack 的 `requested` 仍由 `HeightPolicy` 或列宽意图决定。

### 2. 坐标、整数舍入与证据生命周期

所有比较都使用 padded slot 坐标，而不是原生内框、当前 observed frame 或动画中的 presented frame：

- **宽度**：`available` 是列在当前布局中的共同槽宽，即已解析 `WidthIntent` 的 slot 点数，不含列间额外 gap。每个成员的 outer-frame min/max 加一次 `2 * padding_h` 后换入 slot 坐标；渲染时再从共同槽宽减回该成员的 padding。
- **高度**：`available` 是 column/Deck viewport 可用于排列 padded item slot 的高度。每个成员的 outer-frame min/max 加一次 `2 * padding_v` 后换入同一坐标。Stack item 的 `requested` 来自 `HeightPolicy` 的份额分配；Deck 中可适配 item 的 `requested` 是完整 viewport 高度。

数值规则必须唯一，避免不同实现路径在边界处得到不同 Stack/Deck 决策：

1. 已解析的 `available`、`requested` 和约束先留在受限点的精确表示中；在进入 `AxisFit` 前各舍入一次到整数 slot 点。
2. 舍入采用 Rust `f64::round` 的语义，即中点远离零；本域中的尺寸通常非负，因此中点等价于向上取整。
3. 每个 native outer-frame 边界只做一次 padding 换算：`slot = saturating_add(native, 2 * padding)`；最小 slot 钳到至少 `1`。不得先按成员分别渲染、再从 observed frame 反推并二次加 padding。
4. 合并、`AxisFit` 比较和 effective 计算都在整数上进行。frame 渲染时只做一次反向 padding；不得对 min 与 max 分别使用不同舍入策略。
5. non-finite 输入、负 padding、非正 `available`/`requested` 或整数溢出后的不可表示结果都不是猜测值：它们是 `Unknown`/pending，必须等待新的可信输入。比较不使用 epsilon；observed frame 等价继续使用现有 ±1 点的读回容差。

`KnownUnbounded` 也必须绑定证据，而不是永久缓存：

- 每条 native 约束观察绑定 `WinID + WindowIncarnation + NativeSpace`；`WindowIncarnation` 是当前 native surface 的证据，不是一个可跨表面继承的永久窗口属性。
- native surface/incarnation 改变、Space handover 成功接续到新表面、或控制目标被替换时，旧约束立即失效为 `Unknown`；不得把旧 `min/max` 或 `KnownUnbounded` 带过表面边界。
- 对同一个仍有效的 surface，偶发读取失败或缺失记录可以保留上一次可信值并重试；从未得到可信值的轴保持 `Unknown`。失败、malformed 或 missing 永远不能生成 `KnownUnbounded`。
- 迟到的旧 incarnation 读回只能丢弃。即使 `WinID` 相同，也不能把旧表面的答案绑定到新表面。
- 新答案改变当前约束、清除 `Unknown`、或让 `Conflict` 变成可满足区间时，都会结束旧的 presentation generation，并使 settle 计时重新开始。

### 3. Column summary 与 active presentation 是两个事实

不允许再用一个列级 `has_oversized` 同时表示“列中有 oversized item”和“当前 active item 不完整”。派生结果至少包含：

```text
OversizedAxes {
  horizontal: bool,
  vertical: bool,
}

ColumnPresentationSummary {
  has_oversized_horizontal: bool,
  has_oversized_vertical: bool,
}

ActivePresentation {
  item: Option<StackItemId>,
  completeness: Complete | Incomplete { axes: OversizedAxes },
}
```

- `ColumnPresentationSummary.has_oversized_vertical` 表示该列至少一个当前 constraint participant 的 merged vertical `AxisFit` 是 `Oversized`。它是列级事实。
- `ColumnPresentationSummary.has_oversized_horizontal` 表示单个有效列宽已经超过整个 strip viewport。某个 item 或列槽相对当前槽宽为横向 `Oversized`、但扩宽后仍能在 strip 内滚动时，不是列级 Horizontal Oversized。
- `ActivePresentation.completeness` 只看当前 active stack item 自己的有效区域是否完整落在 viewport 内。`Incomplete { axes }` 的轴仍由该 item 自己的 `AxisFit` 决定。
- inactive item oversized 会使列为 `Deck-Oversized`，但不会自动让当前 active item 变成 `Incomplete`。反过来，active 不完整也不会把任何 inactive item 标成 oversized。
- 诊断、Bar 标记和 UI 必须分别报告 column summary 与 active completeness；不得用 `Deck-Oversized` 模式名代替 `ActivePresentation`。

### 4. 列 presentation 的派生规则

presentation mode 是 `LayoutStrip`、viewport、presentation participants 和可信约束的纯派生结果，不写回布局结构。先按原策略计算 Stack item 的 requested/effective heights，再求：

```text
stack_content_height =
  sum(effective vertical sizes of presentation-participating stack items)
```

在选择模式前先应用约束门：任一 constraint participant 为 `Unknown` 时列处于 `PresentationPending`；任一已知轴为 `Conflict`，或存在明确 unsupported/coupled constraint 时处于 `PresentationBlocked`。只有所有相关轴都可分类时才比较下列模式：

| 稳定且可提交时条件 | 模式 | 几何规则 |
| --- | --- | --- |
| `stack_content_height <= viewport` 且无 Vertical Oversized | `Stack` | 保留原 stack 顺序与高度策略；可能因 max 留下纵向 Slack |
| 内容超过 viewport，且所有参与者都没有 Vertical Oversized | `Deck-Fill` | 每个可适配 item 请求同一完整 viewport 区域；受 max 限制时使用 max 并留下 Slack |
| 任一参与者为 Vertical Oversized | `Deck-Oversized` | 可适配 item 仍请求 viewport；oversized item 以原生下限为目标并锚定顶部并存于 active 之后 |

`Deck-Fill` 是规范名；没有 max 限制时也可描述为 Deck-Full。stack 内容溢出本身不是 Vertical Oversized：它只是选择 Deck-Fill 的原因。Vertical Oversized 必须由单个 item 的 merged `min > viewport` 证明。

Deck 中所有 item 共享同一 top-left origin。可适配 item 请求 viewport 高度；受 max 限制时停在 max，不为了覆盖其他窗口而越过约束。若某个 item oversized，其 frame 从 viewport 顶部开始并允许延伸到 viewport 下方。不得制造负坐标 sliver、隐藏 parking、截图缩略图或 minimize 替代品来伪装完整可见。

### 5. 横向回退不是第二种布局

宽度也走同一个 `AxisFit`，但横向没有 Deck 模式。列宽是所有 constraint participant 共用的槽，因此先对该列所有 item 的合并宽度区间再做一次同样的 per-axis merge（`min = max(item min)`、`max = min(item max)`；任一 item `Unknown` 仍使列宽 `Unknown`）：

1. 当列合并后的 `min width > 当前可用槽宽` 时，先扩宽有效列槽至 `min width`，由 `StripOffset` 横向滚动来查看；这仍是正常 strip 内容，不是 Horizontal Oversized。
2. 只有单个有效列宽大于整个 strip viewport 时，才标该列为 Horizontal Oversized。多个正常列宽之和大于 viewport 是普通横向滚动，不是 Horizontal Oversized。
3. 原生 `max width` 小于可用槽宽时保留 Slack，有效宽度不得越过 max；不得为了铺满 strip 而把窗口拉宽。
4. 横向 oversized 时锚定列的前缘，允许通过 strip offset 查看其余部分；不得伪造可完整容纳的 frame。

横纵轴结果互不覆盖：Horizontal Oversized 不自动触发 Vertical Deck，Vertical Deck-Oversized 也不自动把列宽标成 Horizontal Oversized。该事实写入 `ColumnPresentationSummary.has_oversized_horizontal`，不进入 `ActivePresentation`，除非当前 active item 自身的横向 effective frame 也超出 viewport。

### 6. Intent 与 presentation write 的边界

authored intent 与 presentation effect 的写入权限必须由类型和事务来源保证，而不是靠调用顺序约定：

| 写入来源 | 可以写 authored intent？ | 允许的动作 |
| --- | --- | --- |
| 已接受的布局/高度/宽度命令 | 是，且只通过该命令的 intent writer | 写 `WidthIntent`、`HeightPolicy`、权重或 membership |
| 真实 external resize（不是 Spool 派生写入） | 是，按 ADR 0011/0015 的 fresh、stable、版本绑定条件 | 调外部 adoption writer；是否由人触发不作额外断言 |
| 因已接受 authored edit 失败的 ADR 0011 alignment | 是，仅限该失败的 authored edit 仍拥有字段 | `align_column_width`、`align_stack_item_height` / `set_height_weight_for_alignment` |
| `AxisFit`、Column summary、Deck/Stack 模式派生 | 否 | 只返回纯派生值 |
| Deck geometry、frame retry、raise、focus transaction | 否 | 只写 `DesiredWindowFrame`/presentation 事务和 native effect |
| readback、constraint refresh、motion sampler、失败诊断 | 否 | 只更新 observation、outcome、evidence 与诊断 |

具体禁止规则：

- `AxisFit`、Stack/Deck 选择和 Deck geometry projector 不得调用 `set_width_intent`、`set_height_policy`、stack weight writer 或任何 external adoption/alignment 入口。
- Deck/AxisFit 产生的 frame 写、readback 失败、bounded retry 和 final mismatch 不得调用 `align_column_width`、`align_stack_item_height` 或 `set_height_weight_for_alignment`。这些方法只属于 ADR 0011 的失败 authored-edit 路径。
- 每个 frame 事务必须携带 `FrameWriteOrigin`：至少区分 `AuthoredLayoutEdit { bound_revision }`、`DeckPresentation`、`AxisFitConstrainedTarget`、`FocusRaise`。reconciler 只有在 origin 是 `AuthoredLayoutEdit` 且版本闸门仍匹配时才可进入 alignment；其他 origin 即使读回失败也只能产生该 presentation 的 failure/pending。
- origin 由最终 target 的派生链决定，不由发起命令决定。只要 target 经过 Deck geometry 或 AxisFit effective projection，就必须标成对应的 presentation origin，不能再标成 `AuthoredLayoutEdit`，即使该派生链的输入来自一次 authored edit。
- presentation 写入成功或失败都不得合成一个“external resize”事件。真实 external resize 要求没有匹配的 Spool 写入事务，并满足 ADR 0001/0011 的 quiet、stable 与版本约束。
- focus raise 可以更新已确认 focus 和 presentation active memory，但不得改宽度、高度、权重、membership 或任何 authored size intent。
- 约束 refresh 只能改 native evidence；`KnownUnbounded`、`Conflict`、Slack 或 effective size 都不能成为新的 authored choice。

因此，在 Deck/AxisFit 路径内，observation 驱动的 authored-intent 修改只有真实 external resize 一个入口；ADR 0011 对失败 authored edit 的 alignment 是另一条独立、带 revision/解析槽宽绑定的路径，不能被 presentation 写入借用。

### 7. `PresentationPending`、`PresentationBlocked` 与提交事务

每列有一个与派生 candidate 分开的控制状态：

```text
PresentationControl =
  Ready   { committed: CommittedPresentation }
  Pending { hold: Option<CommittedPresentation>, reason: PendingReason }
  Blocked { hold: Option<CommittedPresentation>, reason: BlockedReason }
```

`PendingReason` 至少包括 `MissingConstraint`、`StaleIncarnation`、`ViewportUnknown`、`FrameMotion`、`ReadbackInFlight`、`FocusTransaction`、`OverviewActive`、`AwaitingSettle`。`BlockedReason` 至少包括 `ConstraintConflict`、`UnsupportedConstraint`、`PresentationRefused`、`PresentationUnconfirmed`。

`Pending` 是可等待更多正确证据的暂不可决状态；`Blocked` 是已有证据明确拒绝当前总状态、或 bounded attempt 已耗尽的状态。unknown 不能升级成 `Blocked(ConstraintConflict)`；`Conflict` 也不能降级成普通 pending。

进入 `Pending` 或 `Blocked` 时：

- `hold` 只保存最后一次已确认的 presentation 和已确认 focus，供诊断与保持可见状态使用，**不得被当作新的 frame 目标继续提交**。已经溢出的旧 Stack 不允许因为“当前 mode 还是 Stack”而继续写 frame。
- 该列停止所有新的 presentation-derived frame write、raise、active 切换和 focus effect。不得自动 rollback、猜测 frame、改用 unbounded、删除成员或把当前目标写入 authored intent。
- 已发出的一个 native write 无法撤销；允许它完成并由 observation 记录实际结果，但在离开 `Pending`/`Blocked` 前不得以该结果启动下一个目标。
- 已有窗口保持最后确认的 native frame 或该次已发出写入稳定后的实际 frame；Spool 不改写 authored state，也不为了“看起来整齐”再次移动它们。
- 明确用户 focus 可以改变逻辑选择状态，但不能在 blocked 列中提交 raise/focus effect。其他列不受影响；block 是 column-scoped。
- layout edit 仍可按 ADR 0006/0011 被接受。接受 intent 与能否执行 native presentation 是两件事。

退出条件和提交顺序固定如下：

| 当前状态 | 退出所需的证据 | 之后 |
| --- | --- | --- |
| `Pending(MissingConstraint/StaleIncarnation)` | 每个 required constraint participant 都在当前 `WinID + WindowIncarnation + NativeSpace` 上有可信 bounded/unbounded 轴证据 | 重新派生；通过稳定门后进入 Ready |
| `Pending(ViewportUnknown)` | 当前 display/Space 的 viewport 有稳定、非零 extent | 重新派生并重新计时 |
| `Pending(FrameMotion/ReadbackInFlight)` | 所有相关 frame 事务已确认并稳定，且 observed frame 不再变化 | 记录 outcome，重新派生并重新计时；definitive refusal 或 bounded retry 后仍 mismatch 则转 `Blocked(PresentationRefused/Unconfirmed)` |
| `Pending(FocusTransaction)` | raise/focus 事务得到匹配当前 item/incarnation 的 confirmed focus，或已失败并清除 | 恢复旧 active 或提交新 active，再重新计时 |
| `Pending(OverviewActive)` | Mission Control/Exposé 已结束且桌面/Space 可写 | 从零开始 250 ms 稳定点 |
| `Blocked(ConstraintConflict)` | 同一当前证据的合并区间变成 `min <= max`，或 participant/surface 集合合法变化 | 回到 Pending/重新派生；旧 interval 不能自行“过期成 unbounded” |
| `Blocked(UnsupportedConstraint)` | backend 对同一目标明确改变能力，或 surface/incarnation 合法替换 | 重新读取并派生 |
| `Blocked(PresentationRefused/Unconfirmed)` | 新的 authored intent、participant/surface 变化或明确用户重试打开新 generation | 不得自动重复同一失败 target |

一次模式提交是一个 generation-bound 事务，而不是一次 `Changed<T>` 触发的散装写入：

```text
derive candidate
  -> wait for all evidence and stable point
  -> commit CommittedPresentation { mode, summary, active: active_before }
  -> apply frame targets to every presentation participant
  -> observe/readback until all rounds settle
  -> run one active raise/focus transaction
  -> publish ActivePresentation only after confirmed focus
  -> Ready
```

mode 可以在 frame apply 之前先提交为内部事务状态，但 `ActivePresentation` 不能在 raise/focus 确认前发布。generation 改变、参与者/incarnation 改变、overview 开始、约束失效或新的 authored edit 会取消旧候选；旧 generation 的 readback 不能完成新事务。

### 8. 稳定点、250 ms 重置与 overview 门

presentation mode 可以连续派生，但只能在一个稳定点提交。稳定门要求：

- 不处于 `ColumnScrolling`、Deck active 输入事务或窗口 geometry gesture；
- 没有未完成的布局结构编辑、viewport 改变或可信 constraint 更新；
- 没有 `WindowFrameMotion`、未完成的 frame write/readback/retry，且所有相关 observed frame 已稳定；
- 没有尚未 settle 的 raise/focus transaction；
- Mission Control、App Exposé、Show Desktop 等 overview 未激活，当前 Native Space 可见或明确允许编辑；
- 上述条件连续保持 **250 ms**（初始工程值，需真机验证，不是已测事实）。

实现必须维护一个 presentation generation 和一个单调时钟时间戳。以下任一事件都会把 250 ms settle 计时重置为零，并在情况恢复后重新等待完整 250 ms：

- `LayoutStrip` membership、顺序、WidthIntent、HeightPolicy、weights 或 viewport identity/extent 变化；
- presentation/constraint participant set 变化，或任一 `WinID`、`WindowIncarnation`、NativeSpace、native target 变化；
- 任一约束从 unknown 到 known、值改变、变成 conflict 或失效；
- 任一 frame 进入 motion、发生 write/retry、readback 与上次不同、读回仍在动画中，或 frame 事务进入/离开 pending；
- Deck 输入、active 请求、raise/focus transaction 开始或完成；
- overview 开始/结束、Space 切换、display reconnect 或 session 状态变化；
- 任何会改变 candidate mode、summary 或 active completeness 的输入。

计时不能在上述条件仍为真时“后台继续”。一次坏 readback、短暂 viewport 未知或约束读取失败不触发立即切换；它进入 `Pending`，保持 `hold` 但冻结 effect，恢复后从零计时。

Mission Control/Exposé active 时不提交 presentation mode 变更，也不开始新的 Deck frame write、raise、active 切换或 focus transaction；250 ms 计时暂停并重置。已有 commit/窗口保持原状，layout intent 仍可接受。overview 结束后必须重新读取稳定 viewport、constraint 和 frame，再从零等待 250 ms。ADR 0011 对一般 layout realization 的写回/判断规则不被本节替代，但 Deck presentation 的 effect generation 在此门内。

为避免模式抖动，使用滞回：

- 进入 Deck：稳定点仍有任意正的 `stack_content_height > viewport`；任一 Vertical Oversized 在 constraint settle 后也进入 Deck-Oversized；
- 退出 Deck 回到 Stack：没有 Vertical Oversized，且 `viewport - stack_content_height >= max(24 pt, 2% viewport height)`，形成退出死区；
- constraint 读取失败、viewport 暂时未知或处于动画中时，不因一次坏样本切换；
- 这些阈值属于 presentation policy 的内部边界，首版不暴露为用户配置；以后若要配置，也只能暴露带安全下限的 enter/exit/settle 参数，不能让滚动 delta 直接驱动模式。

### 9. Deck input、participant 集合与 raise/focus 事务

#### Participant 集合

三个集合必须分开计算，不能用同一个“可见窗口列表”代替：

| 集合 | 成员 | 用途 |
| --- | --- | --- |
| Layout participants | `LayoutStrip` 中全部 stack items 及其 admitted members，包括暂时 inactive、minimized、hidden、ordered-out 的成员 | 决定 authored membership/order 与策略所有权；Deck 永不修改 |
| Constraint participants | 当前 presentation-participating item 的 live native members，包括非选中的 native-tab 成员；按当前 surface/incarnation 合并约束 | 决定 item/column 的 AxisFit、summary 与 Deck 模式 |
| Focus/switch participants | 至少有一个 eligible presenting member 的 stack item；inactive Deck item 仍可切换 | 决定 active 导航、focus 继承与 raise 目标 |

处理规则：

- native tab 是 stack item 的内部事实，不是新的 Deck item 或可切换候选。tab 切换只更新该 item 的当前 native control target；若新 target 的 incarnation 尚无当前约束，整列进入 `Pending(StaleIncarnation)`。
- inactive Deck item 仍可切换；只有没有任何 eligible presenting member 的 item 才不进入 focus/switch 集合。
- user-minimized、hidden、unavailable、window-level ordered-out 且无 presenting surface 的 item 保留 layout/membership 与 authored intent，但不作为 active/focus 目标，也不为了 Deck 自动 unminimize/order-in。其恢复 presentation 时重新进入约束读取和 settle，不继承旧 surface 的约束。
- native fullscreen 不属于 strip/Deck；floating 不进入 Deck。对它们的显式 focus 继续走各自层。
- 一个 item 的 inactive native tab 即使暂时 ordered-out，只要该 item 还有 eligible member，仍是共享 frame 的 constraint participant；不能让后来的 tab 选择把已提交几何悄悄变成另一个约束空间。
- 若 constraint participant 的 evidence 缺失，不跳过它，也不把它当 unbounded；整个受影响列进入 `Pending`。layout-only 的不可用 item 不会仅因为不在屏幕上就删除。

#### Deck 滚轮与热区

Deck 的垂直输入是 active navigation，不是 `Column Scroll Offset`：

- 在 Deck-Fill/Deck-Oversized viewport 内，垂直滚轮向下请求下一个 eligible item，向上请求上一个；水平滚轮不改变 Deck active。
- 一个滚轮 notch 或一个累计到现有 scroll-step 阈值的连续 trackpad delta 最多产生一个 `DeckStep`；delta 大小不得按比例跳过多个 item。方向变化会清空未消费的累计 delta。
- 上/下热区每次 pointer entry 或 click 最多发出一个 previous/next 请求；按住或 pointer 停留在热区内不自动重复，必须离开再进入或再次 click。
- Deck 候选按 stack 顺序过滤到 focus/switch participants；导航跳过 unavailable、minimized、hidden、fullscreen、floating 和没有 presenting surface 的 ordered-out item，但不重排 LayoutStrip。首尾不 wrap：到端点时无效果并记录诊断。
- Deck active 切换期间输入被消费但不排队。已有 raise/focus transaction、`PresentationPending`、`PresentationBlocked`、overview active 或 250 ms mode settle 尚未完成时，额外的 DeckStep 被拒绝，不能形成积压。
- Stack mode 下垂直滚轮仍走 ADR 0022 的 column scroll；热区仍按既有 stack item 导航。进入 Deck 后不得再写 Stack 的纵向 offset，退出 Deck 后 offset 按新 content/viewport 重新 clamp。
- Deck 输入只改变 presentation active intent；不写 `LayoutStrip`、HeightPolicy、weights、native tab selection 或 authored size intent。

#### Raise/focus 事务

`AXRaise` 可能成功返回却改变应用的 key/main window，或根本没有产生期望 focus，因此 raise action 的返回值不是 success evidence。每次 active 切换使用一个事务：

1. 事务开始时保存 `active_before`、目标 `StackItemId`、预期 eligible member/surface/incarnation 和 generation。
2. 目标 frame 必须先通过 geometry/readback 稳定门；不得先 raise 旧 active，也不得用旧 active 的 raise 结果推断目标成功。
3. 发起一次 raise/focus 请求，记录 `active_requested`，等待 native focus observation；不把 `active_requested` 写成 confirmed focus。
4. 只有观察到属于目标 stack item、当前 eligible surface/incarnation 的 confirmed focus 后，才发布 `ActivePresentation` 并清空事务；若观察到其他窗口，按既有 focus policy 判为冲突/failed，不按几何或 AX chrome 改选身份。
5. raise 被明确拒绝、事务超时或 focus 落到错误 item 时，报告 activation failure，丢弃 requested active，保留 `active_before` 与已确认 focus；不调用任何 intent alignment。
6. 事务期间冻结新的 DeckStep、mode commit、frame target 和额外 raise/focus。事务结束后重新从零等待 250 ms 才能改变模式。

#### Active 派生

- 列内有 confirmed focus 时，active 必须对应其 stack item；没有时保留 presentation-only 的 last-active memory。memory 不再是 focus/switch participant 时，按 stack 顺序选第一个 eligible item。
- active presentation 不反过来制造 focus。`focused item` 与 `ActivePresentation.item` 只有在 focus 事务确认后才可以相等地发布。
- inactive item 保留在 active 后面；切换只改变 raise/focus，不创建缩略图、不 minimize、不 order-out。

### 10. 第一版边界与已知风险

第一版只使用普通窗口 geometry 与 raise/focus。不得引入截图缩略图、minimize fallback、window-level order-out、私有 AX 推测或跨表面身份匹配。

以下是必须通过真机验收的风险，不能先写成保证：

- **透明/半透明窗口**：inactive Deck 窗口可能透过 active 窗口可见，不能承诺视觉上只看到一个 item；
- **Mission Control / Exposé**：提交门可以避免在 overview 中切换模式，但系统如何排列、命中测试和恢复后的 z-order 仍需真机验证；
- **AX 与辅助功能**：inactive 窗口仍可能被 AX 树、窗口列表、辅助功能导航或应用切换器读到；Spool 自己的 active 不等于系统只暴露 active；
- **z-order 与命中测试**：AXRaise 可能同时改变应用的 key/main window，且不保证全局 z-order；透明窗口、max Slack 或 oversized 背景可能露出并可被点击；
- **相同尺寸请求**：不同 app 可能拒绝完全相同的 frame、使用动画中的中间值或返回不一致的读回；这些只能是 realization failure，不能反推 AxisFit 或改写 intent；
- **原生 tab/多窗口**：一个 item 的多个成员必须按当前 constraint participant 规则整组满足约束；不能 hide 整个 application，也不能把一次 tab 选择当成新 item。

当前证据只覆盖特定 macOS 版本上的负坐标钳制观察，且当时正常 frame commit 仍被 `UnsupportedConstraint` 挡住；[现场记录](../reviews/stack-vertical-offscreen-clamping-2026-10-25.md)不能证明 Deck 已在真实桌面实现或通过。

### 11. 与其他 ADR 的关系

- [ADR 0006](0006-declarative-state-driven-window-management.md)：`AxisFit`、summary、Deck 和 presentation transaction 都是派生的 effect 目标，不是新的布局 intent 源。可见性限制不能删除已接受的 layout edit。
- [ADR 0007](0007-explicit-intent-ownership-and-realization.md)：原生约束产生 effective size，但不覆盖 `WidthIntent`、height policy、weights 或 stack membership。
- [ADR 0011](0011-realization-outcomes-and-alignment.md)：写入与读回决定 realization outcome；只有绑定到失败 authored edit 的 round 才能进入 alignment。Deck/AxisFit frame、retry、readback failure 不得借用该路径；读回失败也不等于 oversized。
- [ADR 0013](0013-space-handover-only-native-identity.md)：native tab 的跨表面连续性仍只由 Space handover 证明；Deck active 绑定 stack item，不绑定表面或几何。约束必须随 incarnation 失效。
- [ADR 0016](0016-native-fullscreen-is-a-window-fact.md)：fullscreen window 不属于 strip 或 Deck；退出 fullscreen 通过普通 admission 回来。
- [ADR 0022](0022-columns-are-vertically-scrollable-content-surfaces.md)：保留其 Stack 内容高度、per-column offset、focus continuity 与 Slack 规则；本 ADR 收窄其稳定溢出路径，稳定后可由 Deck 取代 Stack 的纵向滚动呈现。横向 [ADR 0017](0017-the-strip-is-a-scrollable-surface.md) 的 strip offset 不变。

## Implementation slices

本 ADR 不包含代码。按以下顺序拆分，且不得把首项和任何 native/Deck 接入合并：

1. **只做 pure AxisFit slice。** 在一个无 ECS `World`、无 Bevy system/resource/component、无 AppKit/WindowManager 的纯模块中实现并测试：
   - 单轴 `AxisFit` 的 Fill/Slack/Oversized/Conflict；
   - 同一 item 多成员 per-axis merge；
   - padding 从 native 到 slot 的恰好一次换算；
   - 整数舍入、saturating/不可表示边界；
   - `Unknown`、`KnownUnbounded`、`Conflict` 的优先级与 mixed-member 行为；
   - 横纵轴独立。
   该 slice 不实现 Column summary、Deck mode/geometry、frame write、raise/focus，也不接 ECS、AppKit 或 launchd。
2. 纯 presentation 模型与状态机：`ColumnPresentationSummary`、`ActivePresentation`、Stack/Deck 决策表、`PresentationPending/Blocked/Ready`、settle generation；全部用 mock 值测试，不产生 native effect。
3. intent/presentation 边界的类型化事务来源：`FrameWriteOrigin`、alignment 调用闸门与禁止路径测试；不得让 Deck origin 进入 alignment。
4. Deck geometry projection：可适配 item 的 viewport 请求、max Slack、oversized item 顶部锚定、active completeness；先做纯 projection。
5. Deck input 与 raise/focus transaction：滚轮/热区归一化、participant 过滤、confirmed focus、失败保持和 250 ms 重置。
6. runtime 接入与诊断：gesture、constraint refresh、viewport、overview、native incarnation 和 frame readback；保持其他列与既有 layout realization 不受影响。
7. 真机验收：透明窗口、Mission Control/Exposé、AX 枚举、命中测试、z-order、native tabs、多显示器、user-minimized 与 fullscreen。在这些证据成立前保持首版边界。

## Consequences

- 宽高约束有了同一套可测试的纯分类，不会再因调用方向不同而把 Slack、Conflict 或读回失败误报为 Oversized。
- 合法但无法纵向排下的 stack 可以保留全部意图并自动进入 Deck，而不是依赖不可靠的离屏坐标或删除成员。
- 已溢出的 Stack 不再因 constraint unknown/conflict 继续提交；presentation effect 会冻结在明确的 Pending/Blocked 状态，等待可验证证据。
- Deck 派生写入、重试和读回不能改写 authored intent；真实 external resize 仍是 observation 驱动 intent 的唯一外部入口。
- 稳定后返回 Stack 仍恢复原策略；Deck 不需要成为持久化结构。
- 首版仍有透明窗口、Mission Control、AX 可访问性与 z-order 风险，不能把这些风险当作已解决。
