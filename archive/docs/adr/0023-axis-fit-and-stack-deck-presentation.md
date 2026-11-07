# 用统一轴适配派生 Stack 与 Deck presentation

> **术语注记（2026-10-26）**：本文写于旧名时期，文中 `Deck` 现称 **Column Tabs**
> （代码前缀 `Tabs`），文中 `Tabs`（原生标签组）现称 **Native Tabs**。正文保留原词以保留
> 当时的决策与证据，术语映射见 [ADR 0026](0026-column-tabs-vs-native-tabs.md)；文中提到的
> `Column::NativeTabs` / `StackItem::NativeTabs` 标识符已由
> [ADR 0027](0027-logical-window-items.md) 移除——原生标签组现在是单个 `WindowItem`
> 的 backing 细节。

Status note: clickable edge input described below was removed by
[ADR 0025](0025-visible-sliver-parking.md). Deck navigation is command-driven;
screen-edge clicks always belong to native windows.

Status: Accepted design, 2026-10-25（第三次审查修订）；部分被 [ADR 0024](0024-tiling-eligibility-floating-and-deck-commands.md) 收窄/取代。本文只确定设计与实现边界；尚未实现，也未经完整真机验收。它部分收窄 [ADR 0022](0022-columns-are-vertically-scrollable-content-surfaces.md) 对“稳定溢出 stack 仍以纵向滚动呈现”的假设，但不删除其 Stack 内容面、offset 或焦点连续性模型。第三次修订把列内 selection、全局 confirmed focus、写入权限、稳定呈现状态和写事务阶段分开；这些是本次设计的一部分，不是已实现事实。**Amended:** [ADR 0032](0032-unknown-and-undeclared-native-size-evidence.md) adds a third answer, `Undeclared` (the WindowServer's all-zero record), beside `Unknown` and `KnownUnbounded`; this document's rule that `Unknown` never becomes a bound is unchanged. **Superseded in part:** ADR 0024 取代 `Deck-Oversized`、oversized item 进入 Deck/借横向滚动查看、所有 Deck item 共用 top-left，以及未配置修饰键的垂直 roll 自动切换 Deck；它保留 AxisFit、Unknown/Conflict/Slack、PresentationOnly、合法内容溢出的 Deck-Fill、focus transaction、先 frame 后 focus 和不伪造身份/不隐藏等规则。

## Context

宽度和高度目前都能观察原生最小/最大尺寸，也都会遇到三类不同事实：窗口能接受某个尺寸、布局允许的可用空间、以及写入后 macOS 实际读回的尺寸。把这些事实压成一个 `blocked`、`oversized` 或“无约束”布尔值，会混淆以下情况：

- 原生最小尺寸大于当前槽宽，但列仍可扩宽并由 strip 横向滚动；
- 原生最大尺寸小于可用空间，必须保留 Slack，不能为了填满而越过上限；
- 原生 `min > max`，这是矛盾约束，不是 oversized；
- 写入失败或读回不一致，这是 realization failure，不是尺寸分类；
- 一个 stack item 的多个 native tab/window 必须同时满足其当前有效的成员约束，且横纵轴应各自判断。

纵向 stack 还会遇到 ADR 0022 已描述的合法溢出：每个 item 都能单独放进 viewport，但多个 item 的有效高度之和超过 viewport。继续把它们排成超出 viewport 的 stack，会让离屏窗口在真实 macOS 上以不可靠的方式被钳制；已有现场记录只证明了当前测试环境中的负坐标限制，不能外推为所有 macOS 或所有原生写入路径的行为。需要一种不删除布局意图、也不假装窗口完整可见的 presentation 回退。

第二次和第三次审查还暴露了四个结构性风险：`PresentationOnly` 的 Deck 派生写入及其 readback/retry 若进入 intent alignment，presentation 就会反过来改写作者布局；非焦点列若等待全局 focus 才发布 active，会形成无关列之间的发布死锁；把 `PresentationSettlement::Pending` 当作“禁止一切写入”会让等待自身写/readback 或 focus 的事务永远无法前进；而用 `saturating_add` 吞掉数值溢出，会让不可表示的 frame 冒充可信几何。下面把纯分类、列内选择、全局 focus、写入权限、稳定状态和事务阶段明确分层。

## Decision

### 1. 纯轴投影 `AxisFit`

`AxisFit` 只接收已解析、可信的数值，不读 ECS、AppKit 或 WindowServer，也不执行任何写入。横轴与纵轴使用同一个函数。实现边界是纯值计算，而不是“在 presentation system 里顺便算一下”。

每个成员在每个轴上的证据必须保留三种状态：

```text
NativeAxisEvidence =
  Unknown                         // 没有当前表面/incarnation 的可信答案
  KnownUnbounded                  // native 明确声明该轴无界
  Known { min: i64, max: i64 }

MergedAxisEvidence = Unknown | KnownUnbounded | Known { min: i64, max: i64 }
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

多个 native tab/window 构成一个 `StackItem` 时仍按这一规则整组合并；显式 `KnownUnbounded` 成员不施加边界，但不会吞掉另一个成员的 `Unknown`。合并使用 checked max/min 与 checked padding；若合并得到 `min > max`，该轴是 `Conflict`，不是 `Oversized`。

轴投影的输入固定为整数 slot 点：

```text
A = available
R = requested
(L, U) = the merged known interval

validate A, R, L, U with checked i64 conversions
if inputs are unrepresentable: Unrepresentable
else if A <= 0 or R <= 0:   Unrepresentable
else if L > U:              Conflict
else if L > A:              Oversized
else if U < A:              Slack
else:                       Fill

effective =
  Unrepresentable => None             // Column -> Blocked(Unrepresentable)
  Conflict  => None                    // Column -> Blocked(ConstraintConflict)
  Oversized => clamp(R, L, U)          // may exceed A
  Fill/Slack => clamp(R, L, min(U, A))
```

`KnownUnbounded` 等价于 `L=1, U=+∞`，因此通常得到 `Fill`，其 effective 为 `clamp(R, 1, A)`。判定顺序固定为 `Unknown` → `Conflict` → `Oversized` → `Slack` → `Fill`; `Unrepresentable` 是投影错误，不是第五个 fit 分类。

首项纯实现应围绕下面这个返回值编写，避免把证据缺失和算术失败混成一种“未知”：

```text
AxisProjectionOutcome =
  Classified { fit, effective: i64, slot: SlotExtent }
  | UnknownEvidence             // 仅来自 missing/malformed/unusable native observation
  | Unrepresentable             // checked arithmetic 或最终 frame conversion 失败

fn project_axis(slot, requested, merged_evidence) -> AxisProjectionOutcome:
    validate slot > 0 and requested > 0
    match merged_evidence:
        Unknown => UnknownEvidence
        KnownUnbounded => effective = checked_clamp(requested, 1, slot.available)
        Known { min, max } =>
            classify min/max against available using i64 comparisons
            effective = checked_clamp(requested, min, max-or-available)
    checked_convert(effective, frame_integer_type)
        or Unrepresentable
```

四个 presentation 分类的含义是固定的：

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

1. 已解析的 `available`、`requested` 和约束先留在受限点的精确表示中；在进入 `AxisFit` 前各舍入一次到整数 slot 点。投影中的整数类型是 `i64`，不得用无限哨兵参与加法。
2. 舍入采用 Rust `f64::round` 的语义，即中点远离零；本域中的尺寸通常非负，因此中点等价于向上取整。非 finite 的原生值是不可用观察，不是整数事实。
3. 每个 native outer-frame 边界只做一次 padding 换算：`padding_points = checked_mul(2, padding)`，`slot = checked_add(native, padding_points)`，最小 slot 钳到至少 `1`。不得先按成员分别渲染、再从 observed frame 反推并二次加 padding，也不得用 `saturating_*` 替代错误处理。
4. 合并、`AxisFit` 比较、stack content 求和和 effective 计算都使用 `i64` checked arithmetic。frame 渲染时只做一次反向 padding；不得对 min 与 max 分别使用不同舍入策略。
5. 只有原生观察缺失、malformed 或不可用（包括不能形成当前表面/incarnation 的可信值）才是 `Unknown`。负 padding、非正 `available`/`requested`、负数转换或任何 checked arithmetic/最终 frame 表示溢出都是 `Unrepresentable`，由列进入 `Blocked(Unrepresentable)`；它们不能静默饱和，也不能伪装成 `Unknown`。比较不使用 epsilon；observed frame 等价继续使用现有 ±1 点的读回容差。
6. `KnownUnbounded` 不是 `i64::MAX`：它是独立 variant；effective clamp 在无界上界时直接使用 `A`，不做 `i64::MAX + padding` 一类运算。把 effective `i64` slot 写入现有 frame 类型前再做一次 checked conversion；失败仍为 `Unrepresentable`。

`KnownUnbounded` 也必须绑定证据，而不是永久缓存：

- 每条 native 约束观察绑定 `WinID + WindowIncarnation + NativeSpace`；`WindowIncarnation` 是当前 native surface 的证据，不是一个可跨表面继承的永久窗口属性。
- native surface/incarnation 改变、Space handover 成功接续到新表面、或控制目标被替换时，旧约束立即失效为 `Unknown`；不得把旧 `min/max` 或 `KnownUnbounded` 带过表面边界。
- 对同一个仍有效的 surface，偶发读取失败或缺失记录可以保留上一次可信值并重试；从未得到可信值的轴保持 `Unknown`。失败、malformed 或 missing 永远不能生成 `KnownUnbounded`。
- 迟到的旧 incarnation 读回只能丢弃。即使 `WinID` 相同，也不能把旧表面的答案绑定到新表面。
- 新答案改变当前约束、清除 `Unknown`、或让 `Conflict` 变成可满足区间时，都会结束旧的 presentation generation，并使 settle 计时重新开始。

### 3. Column summary、列内 selection 与全局 focus 是三个事实

不允许再用一个列级 `has_oversized` 同时表示“列中有 oversized item”和“当前 active item 不完整”；也不允许把列内 active 的发布绑定到全局 confirmed focus。派生结果至少包含：

```text
OversizedAxes {
  horizontal: bool,
  vertical: bool,
}

ColumnPresentationSummary {
  has_oversized_horizontal: bool,
  has_oversized_vertical: bool,
}

ColumnSelection {
  item: Option<StackItemId>,
  reason: Remembered | ConfirmedFocusVisit | DeckStep | FirstEligibleFallback,
}

ActivePresentation {
  item: Option<StackItemId>,
  completeness: Complete | Incomplete { axes: OversizedAxes },
}

FocusedActive = None | {
  column: ColumnId,
  item: StackItemId,
  confirmed_focus: WindowKey,   // observed native fact only
}
```

- `ColumnPresentationSummary.has_oversized_vertical` 表示该列至少一个当前 constraint participant 的 merged vertical `AxisFit` 是 `Oversized`。它是列级事实。
- `ColumnPresentationSummary.has_oversized_horizontal` 表示单个有效列宽已经超过整个 strip viewport。某个 item 或列槽相对当前槽宽为横向 `Oversized`、但扩宽后仍能在 strip 内滚动时，不是列级 Horizontal Oversized。
- `ColumnSelection` 是每列独立的 remembered selection。它可以在列没有全局 focus 时由 Deck 输入、fallback 或既有 memory 更新；非焦点列可独立完成 frame 事务并 `Settled`，不产生 raise/focus，也不改变任何其他列。
- `ActivePresentation.completeness` 只看当前列 selection 的 stack item 自己的有效区域是否完整落在 viewport 内。`Incomplete { axes }` 的轴仍由该 item 自己的 `AxisFit` 决定；它不携带“已获得全局 focus”的断言。
- `FocusedActive` 是全局 confirmed focus 的派生投影，只在本轮 focus observation 真实匹配某列某 item 时存在。全局 focus 变化只改变哪一个列是 focused-active，并决定该列是否需要 reveal/raise/follow；它不要求其他列重新发布 active，也不是其他列进入 `Settled` 的前置条件。
- 当 confirmed focus 进入某列的一个 stack item 时，该列 selection 更新为该 item，`reason = ConfirmedFocusVisit`。若 focus 到 untracked/floating/unresolved 目标，所有列仍是 background，各自保留 remembered selection。
- 一个需要把 selection 提升为全局 focus 的 transaction 可有 `AwaitingFocus` 阶段；该阶段确认的只是这个 transaction。无需 focus handoff 的列和 transaction 不等待它。`ActivePresentation` 不伪造 focus；诊断必须并列显示 selection、focused-active 与 native confirmed focus。
- inactive item oversized 会使列为 `Deck-Oversized`，但不会自动让当前 selection item 变成 `Incomplete`。反过来，active 不完整也不会把任何 inactive item 标成 oversized。
- 诊断、Bar 标记和 UI 必须分别报告 column summary、selection/completeness 与 focused-active；不得用 `Deck-Oversized` 模式名代替 `ActivePresentation`，也不得把 `FocusedActive` 当成每列 `Settled` 的全局闸门。

### 4. 列 presentation 的派生规则

presentation mode 是 `LayoutStrip`、viewport、presentation participants 和可信约束的纯派生结果，不写回布局结构。先按原策略计算 Stack item 的 requested/effective heights，再求：

```text
stack_content_height =
  checked_sum_i64(effective vertical sizes of presentation-participating stack items)
  // overflow -> Unrepresentable, never saturate
```

在选择模式前先应用约束门：任一 constraint participant 的原生观察缺失或不可用时列处于 `PresentationSettlement::Pending(NativeEvidenceUnknown)`；任一已知轴为 `Conflict`、任一步 checked arithmetic 不可表示，或存在明确 unsupported/coupled constraint 时处于 `PresentationSettlement::Blocked`。只有所有相关轴都可分类时才比较下列模式：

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

### 6. Intent authority 与 target derivation 是正交的

写入权限不能由“最终 target 是否经过 AxisFit/Deck 投影”推断。`AxisFit` 只改变 effective target 的数值，不改变谁拥有 authored field；`Deck` 只改变派生 presentation，不会因为输入来自布局 state 就获得 authored 权限。每个 `FrameWrite` 必须同时携带彼此独立的两项：

```text
IntentAuthority =
  Authored {
    edit: EditId,
    fields: NonEmptySet<WidthFieldBinding | HeightFieldBinding | PolicyFieldBinding | MembershipFieldBinding>
  }
  | PresentationOnly { presentation_generation: PresentationGeneration }

TargetDerivation =
  AuthoredProjection | DeckProjection | ConstraintRefresh | FocusRaise

FrameWrite {
  presentation_generation: PresentationGeneration,
  write_generation: WriteGeneration,       // monotonic (presentation_generation, attempt)
  authority: IntentAuthority,
  derivation: TargetDerivation,
  projection_chain: Vec<AxisFitStep>,     // may contain AxisFit; never changes authority
  target: IRect,
}
```

`AxisFit` 自身的输入/输出只是纯值；它可以出现在 authored 或 presentation-only 的 projection chain 中，单独没有调用任何 writer 的权限。`derivation` 和 `projection_chain` 用于解释 target 如何得到，`authority` 只用于回答失败后是否可触碰 authored intent。一个 frame target 可同时绑定 width 与 item height 字段，所以 `Authored` 携带非空 field set；每个字段仍分别通过自己的 revision/ownership 闸门。重试沿用原 `authority`、`derivation` 和 field bindings；重启为新 generation 时必须重新授权，不能从旧 transaction 继承。

| 来源 | `IntentAuthority` | 允许的 authored 写入 | 允许的 native/presentation 动作 |
| --- | --- | --- | --- |
| 已接受宽度/高度/equalize/membership 命令 | `Authored { edit, fields }` | 命令入口只调用本字段的 `set_width_intent`、`set_height_policy`、`set_height_weight` 或 membership writer | 该 edit 的 projection、frame write、bounded retry |
| 真实 external resize/gesture 的最终 adoption | ingress 先按 ADR 0001/0011/0015 的 quiet/stable/版本条件形成新的 `Authored { edit, fields }` | 只通过 external observation adoption 入口写该字段 | adoption 后的 projection 与 frame write |
| authored edit 经 `AxisFit`/constraint projection 后失败 | 仍是同一个 `Authored { edit, fields }` | 仅在绑定的 edit 仍拥有该字段时调用该字段的 `align_column_width`、`align_stack_item_height` 或 `set_height_weight_for_alignment` | 失败的最后一轮可完成 ADR 0011 judgement；retry 本身不得顺手 alignment |
| Deck mode、DeckStep、自动重排、raise/focus | `PresentationOnly { generation }` | 无 | Deck geometry、`DesiredWindowFrame`、presentation 状态、raise/focus |
| 没有 authored source 的 constraint refresh、viewport refresh、motion/readback 驱动重新投影 | `PresentationOnly { generation }` | 无 | 只更新 evidence/derived frame；不得 adoption/weight alignment |
| 任何 frame retry/readback 结果 | 沿用发出该 write 的 authority | 不得改变 authority | 只更新该 generation 的 outcome/observation |

具体方法闸门：

- `IntentAuthority::Authored` 的命令入口可调用且只调用 field bindings 对应的 authored writer。`PresentationOnly` 对 `set_width_intent`、`set_height_policy`、`set_height_weight`、membership writer 全部禁止。
- alignment 只在 `Authored` 的最后一轮被判定失败时调用：column width 用 `align_column_width`；stack item height 用 `align_stack_item_height` / `set_height_weight_for_alignment`。调用前必须同时通过 ADR 0011 的 revision（或已解析槽宽）和当前 field ownership 闸门。
- `PresentationOnly` 对 `align_column_width`、`align_stack_item_height`、`set_height_weight_for_alignment`、任何替换 cohort weights 的 helper、以及 external width/height/frame adoption helper 全部禁止。只有由 `PresentationOnly` write 派生的 readback、retry 和 final mismatch 才继承该 authority 并受此限制；由 `Authored` write 派生的 readback/retry 继续携带原 authority，最后一轮失败仍可通过 field-bound alignment gate。
- external adoption 只属于 native observation ingress，不能从 `FrameWrite` 的 readback/motion/失败路径调用。成功的 external adoption 先建立新的 authored revision；即使随后 target 经过 `AxisFit`，失败轮次仍保留该 `Authored` 权限。
- “same target”“same window”“same generation”都不足以授权 alignment。至少还要有同一个仍拥有该 field 的 authored edit；若新 edit、参与者、surface/incarnation 或 viewport 已使旧 generation 失效，旧失败不能改写新值。

### 7. 稳定呈现状态与写事务阶段正交

每列有一个 `PresentationSettlement` 稳定状态和一个独立的 `TransactionPhase`。`PresentationSettlement::Pending` 不是“禁止一切写入”的同义词；它只说明该列还没有完整 stable presentation。真正禁止新 frame/raise/focus 的硬闸门是 `PresentationSettlement::Blocked`。

```text
PresentationSettlement =
  Settled {
    generation: PresentationGeneration,
    stable: StablePresentation
  }
  | Pending {
    stable: Option<StablePresentation>,
    reason: NativeEvidenceUnknown | SettleWindow | FrameInFlight |
            FocusInFlight | OverviewActive
  }
  | Blocked {
    stable_native: StableNativePresentation,
    reason: ConstraintConflict | UnsupportedConstraint | Unrepresentable |
            PresentationRefused | PresentationUnconfirmed
  }

TransactionPhase =
  Selecting { generation, selection }
  | Applying { generation, authority: IntentAuthority }
  | AwaitingFrame { generation, writes: Map<WindowKey, WriteGeneration>, attempts }
  | AwaitingFocus { generation, expected_item, expected_surface }
  | Settled { generation }
  | Failed { generation, reason }

ColumnPresentation {
  selection: ColumnSelection,
  settlement: PresentationSettlement,
  transaction: TransactionPhase,
}
```

`StablePresentation` 是本列最后一组已稳定、属于同一 generation 的 derived mode/summary/active 与实际 native frame。`StableNativePresentation` 只是最后稳定观察到的 native frames，不声称它们等于最新 target。进入 `Blocked` 后保留后者，不为了“整齐”再写一次。

稳定呈现状态与事务阶段分别画，不能把 `PresentationSettlement::Pending` 当作一个 transaction phase：

```mermaid
stateDiagram-v2
    [*] --> Pending
    Pending --> Settled: current generation fully confirmed
    Settled --> Pending: new input or unsettled generation
    Pending --> Blocked: conflict, unsupported, unrepresentable, refusal, or exhausted budget
    Settled --> Blocked: hard failure while reconciling new generation
    Blocked --> Pending: valid new generation/evidence change
```

```mermaid
stateDiagram-v2
    [*] --> Selecting
    Selecting --> Applying: target fully derivable and stable
    Selecting --> Failed: target cannot be derived
    Applying --> AwaitingFrame: issue generation-bound writes
    AwaitingFrame --> AwaitingFrame: same-generation readback/retry
    AwaitingFrame --> AwaitingFocus: frames stable and focus handoff requested
    AwaitingFrame --> Settled: frames stable; no focus handoff
    AwaitingFocus --> Settled: matching confirmed focus
    AwaitingFocus --> Failed: refusal, stable conflict, or focus budget exhausted
    AwaitingFrame --> Failed: refusal, stable mismatch, or write budget exhausted
    Failed --> Selecting: recoverable/new generation
    Settled --> Selecting: new selection or generation
```

关键转换与取消规则：

| 输入/观察 | generation | `ColumnPresentation.transaction: TransactionPhase` | `ColumnPresentation.settlement: PresentationSettlement` |
| --- | --- | --- | --- |
| 非焦点列收到 DeckStep，或 fallback 选出 item | 新 generation | `Selecting → Applying`；不需要 focus handoff 就没有 `AwaitingFocus` | 可独立走到 `Settled`，不改全局 focus |
| 原生 evidence 缺失、malformed 或不可用 | 保留现有 generation，但不可完成 candidate | 无 target 时停在 `Selecting` | `Pending(NativeEvidenceUnknown)`；不生成猜测值 |
| 已知 `Conflict`、Unsupported 或 checked arithmetic/frame conversion 失败 | generation 结束 | `Failed(...)` | `Blocked(...)`；冻结新 frame/raise/focus |
| 所有 participant evidence 完整且 250 ms 稳定 | 同一 generation | `Selecting → Applying` | 仍为 `Pending(SettleWindow)` 直至 frame/focus 完成 |
| frame write/readback 在 motion、暂时无样本或短暂 mismatch | 不递增；retry/readback 使用发出该 write 的 authority | 保持 `AwaitingFrame`，每个 write 的 attempt 递增 | `Pending(FrameInFlight)`；允许本 transaction 的 readback/retry |
| frame stable 且无需 focus handoff | 同一 generation | `AwaitingFrame → Settled` | 本列 `Settled`，不等待其他列或全局 focus |
| frame stable 且需要 focus handoff | 同一 generation | `AwaitingFrame → AwaitingFocus` | `Pending(FocusInFlight)`；只等待本 transaction |
| matching confirmed focus | 同一 generation | `AwaitingFocus → Settled` | 本列 `Settled`；更新 `FocusedActive` |
| 其他稳定 confirmed focus / focus budget exhausted | generation 结束 | `AwaitingFocus → Failed` | `Blocked(PresentationUnconfirmed)`；不伪造 active focus |
| selection、layout input、viewport、constraint、participant 或 incarnation 改变 | 结束旧 generation 并生成新 generation | 旧 phase 立即 `Failed(Superseded)`；不继承旧 write/focus completion | 回 `Pending`；从健康条件起重新计 250 ms |
| 其他列的全局 focus 改变 | 本列 generation 不变 | phase 不变 | 本列 selection/completeness 不变；只重算全屏 `FocusedActive` |
| overview 开始 | 结束旧 generation | 当前 phase `Failed(Deferred)`；已发出的 native write 不可撤回 | `Pending(OverviewActive)`；不启动新效果，结束后新 generation |
| overview 结束 | 新 generation | 等 250 ms 后重新 `Selecting` | `Pending(SettleWindow)` → 按新证据处理 |

`PresentationSettlement::Pending` 稳定状态下的实际写权限由 `TransactionPhase` 决定，而不是由 `Pending` 字面决定：`Pending(FrameInFlight)` 必须允许该 generation 的 readback/retry；`Pending(FocusInFlight)` 必须允许 focus 观察完成该 generation；`Pending(NativeEvidenceUnknown/SettleWindow/OverviewActive)` 没有可执行 target，不能发出新的 native effect。每个 `TransactionPhase` 最多有一个活动 generation，不排队旧目标；新输入替换而非追加。`PresentationSettlement::Blocked` 才统一禁止新 frame write、raise、focus 与 retry，已发出的写入只允许观察其最终实际结果。

每次写入都使用 `WriteGeneration = (PresentationGeneration, per-window attempt)`，并记录预期的 `WinID + WindowIncarnation + NativeSpace + target`：

- retry 保持 `PresentationGeneration`，只递增该 window 的 attempt；最多使用第 9 节的可注入预算。
- readback 只有在 write 之后、绑定当前 generation/attempt，并且 native surface/incarnation 仍匹配时才能完成 `AwaitingFrame`。
- 旧 generation 的 readback、motion、refusal 或 focus 只更新 observation/诊断，绝不能完成新 generation。
- 同一 generation 的 frame readback 不会完成 focus stage；focus observation 也不会完成 frame stage。
- `Positive target match`、`definitive refusal`、`stable mismatch at final checkpoint` 是三种不同结果。只有第三种且 authority 为 `Authored` 时才进入 ADR 0011 的 alignment gate；`PresentationOnly` 的第三种只进入 `Blocked(PresentationUnconfirmed)`。

### 8. 稳定点、250 ms 重置与 overview 门

presentation mode 可以连续派生，但只能在一个稳定点提交。稳定门要求：

- 不处于 `ColumnScrolling`、Deck active 输入事务或窗口 geometry gesture；
- 没有未完成的布局结构编辑、viewport 改变或可信 constraint 更新；
- 没有 `WindowFrameMotion`、未完成的 frame write/readback/retry，且所有相关 observed frame 已稳定；
- 本列没有尚未 settle 的 frame 或 raise/focus transaction；其他列的 focus transaction 不阻塞本列；
- Mission Control、App Exposé、Show Desktop 等 overview 未激活，当前 Native Space 可见或明确允许编辑；
- 上述条件连续保持 **250 ms**（初始工程值，需真机验证，不是已测事实）。

实现必须为每列维护 presentation generation、settle generation 和单调时钟时间戳。以下列内事件会**结束旧 generation**，恢复后建立新 generation 并从零等待完整 250 ms；其他列的无关输入不能重置本列：

- `LayoutStrip` membership、顺序、WidthIntent、HeightPolicy、weights 或 viewport identity/extent 变化；
- presentation/constraint participant set 变化，或任一 `WinID`、`WindowIncarnation`、NativeSpace、native target 变化；
- 任一约束从 unknown 到 known、值改变、变成 conflict 或失效；
- 本列 selection/DeckStep、需要 focus handoff 的 active 请求，或 authored projection input 变化；
- overview 开始/结束、Space 切换、display reconnect 或 session 状态变化；
- 任何会改变 candidate mode、summary 或 active completeness 的 input。

以下事件只重置 **settle generation/250 ms 计时**，不使当前 frame transaction 的 `PresentationGeneration` 失效：

- 本列 frame 进入 motion、发生同 generation 的 write/retry，或 readback 与上次不同；
- 本列 raise/focus transaction 开始或完成；
- 不改变 candidate mode/summary/active completeness 的暂时 readback 抖动。

同 generation 的 retry/readback 必须继续该 transaction；只有上表中的 target/input/evidence 变化才取消它。这样 `PresentationSettlement::Pending(FrameInFlight)` 不会被自己的 retry 重置成永远无法开始的新 generation。

计时不能在上述条件仍为真时“后台继续”。一次瞬时 frame motion 不会立刻改变 mode：它保持在同一 generation 的 `AwaitingFrame`，允许该 transaction 在预算内继续 readback/retry。未被证明不可恢复的 viewport 或 constraint 读取失败使列进入 `PresentationSettlement::Pending(NativeEvidenceUnknown)` 并停止启动新 target；恢复后从零计时。只有 `PresentationSettlement::Blocked` 统一冻结新的 frame/raise/focus。

Mission Control/Exposé active 时不提交 presentation mode 变更，也不开始新的 Deck frame write、raise、active 切换或 focus transaction；250 ms 计时暂停并重置。已有 commit/窗口保持原状，layout intent 仍可接受。overview 开始时当前 presentation transaction 转 `Failed(Deferred)`，已发出的 native write 只观察、不重试；结束后重新读取稳定 viewport、constraint 和 frame，以新 generation 从零等待 250 ms。ADR 0011 对一般 layout realization 的写回/判断规则不被本节替代，但 Deck presentation 的 effect generation 在此门内。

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

- native tab 是 stack item 的内部事实，不是新的 Deck item 或可切换候选。tab 切换只更新该 item 的当前 native control target；若新 target 的 incarnation 尚无当前约束，整列结束旧 generation 并进入 `PresentationSettlement::Pending(NativeEvidenceUnknown)`（诊断原因 `StaleIncarnation`）。
- inactive Deck item 仍可切换；只有没有任何 eligible presenting member 的 item 才不进入 focus/switch 集合。
- user-minimized、hidden、unavailable、window-level ordered-out 且无 presenting surface 的 item 保留 layout/membership 与 authored intent，但不作为 active/focus 目标，也不为了 Deck 自动 unminimize/order-in。其恢复 presentation 时重新进入约束读取和 settle，不继承旧 surface 的约束。
- native fullscreen 不属于 strip/Deck；floating 不进入 Deck。对它们的显式 focus 继续走各自层。
- 一个 item 的 inactive native tab 即使暂时 ordered-out，只要该 item 还有 eligible member，仍是共享 frame 的 constraint participant；不能让后来的 tab 选择把已提交几何悄悄变成另一个约束空间。
- 若 constraint participant 的 evidence 缺失，不跳过它，也不把它当 unbounded；整个受影响列进入 `PresentationSettlement::Pending(NativeEvidenceUnknown)`。layout-only 的不可用 item 不会仅因为不在屏幕上就删除。

#### Deck 滚轮与热区

Deck 的垂直输入是 active navigation，不是 `Column Scroll Offset`：

- 在 Deck-Fill/Deck-Oversized viewport 内，垂直滚轮向下请求下一个 eligible item，向上请求上一个；水平滚轮不改变 Deck active。
- 一个滚轮 notch 或一个累计到现有 scroll-step 阈值的连续 trackpad delta 最多产生一个 `DeckStep`；delta 大小不得按比例跳过多个 item。方向变化会清空未消费的累计 delta。
- 上/下热区每次 pointer entry 或 click 最多发出一个 previous/next 请求；按住或 pointer 停留在热区内不自动重复，必须离开再进入或再次 click。
- Deck 候选按 stack 顺序过滤到 focus/switch participants；导航跳过 unavailable、minimized、hidden、fullscreen、floating 和没有 presenting surface 的 ordered-out item，但不重排 LayoutStrip。首尾不 wrap：到端点时无效果并记录诊断。
- Deck selection 切换期间输入被消费但不排队。本列已有 `Applying/AwaitingFrame/AwaitingFocus` transaction、`PresentationSettlement::Blocked`、overview active 或 250 ms mode settle 尚未完成时，额外 DeckStep 被拒绝；`PresentationSettlement::Pending(NativeEvidenceUnknown)` 可更新 remembered selection 但不能产生 native target，其他列不受影响。
- Stack mode 下垂直滚轮仍走 ADR 0022 的 column scroll；热区仍按既有 stack item 导航。进入 Deck 后不得再写 Stack 的纵向 offset，退出 Deck 后 offset 按新 content/viewport 重新 clamp。
- Deck 输入只改变列内 presentation selection 与可选 focus handoff；不写 `LayoutStrip`、HeightPolicy、weights、native tab selection 或 authored size intent。

#### 列内 active、全局 focus 与可选 raise/focus

列内 active 和全局 focus 是独立的逻辑层次：

- `ColumnSelection` 的 DeckStep、fallback 与 remembered memory 可以独立更新。非焦点列的 DeckStep 只改变本列 selection 和 frame transaction；它不抢全局 focus，也不需要等待任何其他列的 `Settled`。
- `FocusedActive` 只由全局 confirmed focus observation 派生。全局 focus 进入本列 item 时更新本列 selection；离开到其他列、floating 或 untracked 目标时，其他列的 remembered selection 原样保留。
- “focused-active”只决定该列是否需要 reveal/raise/follow。一个 background transaction 可以完成 `AwaitingFrame → Settled`；只有携带 `request_focus = true` 的 selection 才进入 `AwaitingFocus`。
- DeckStep 必须显式携带 `request_focus`：当前 focused-active 列内的命令导航以及对 native sliver/window 的显式激活请求设为 true；背景列中不表示全局激活的滚轮导航设为 false。策略变化不能把已有 background selection 隐式升级为 focus request。
- selection 与 confirmed focus 不要求相同。诊断分别显示 `selection`、`focused_active` 和原生 `confirmed_focus`；任何一项都不能由另外一项伪造。

`AXRaise` 可能成功返回却改变应用的 key/main window，或根本没有产生期望 focus，因此 raise action 的返回值不是 success evidence。需要 focus handoff 的 transaction 按以下顺序执行：

1. `Selecting` 保存 `selection_before`、目标 `StackItemId`、预期 eligible member/surface/incarnation 和 `PresentationGeneration`。无需 focus handoff 时，到第 3 步即结束。
2. `Applying` 只发 `PresentationOnly` frame write；`AwaitingFrame` 必须在同一 generation 内看到所有相关 frame stable。
3. 无需 handoff 时直接 `Settled`：发布本列 `ActivePresentation`，不修改全局 focus，也不启动 reveal/raise。
4. 需要 handoff 时进入 `AwaitingFocus`，保存 `active_before` 和 expected identity；只在 frame 稳定后提交一次 raise/focus。不得先 raise 旧 active，也不得用旧 active 的结果推断目标成功。
5. 只有观察到属于目标 stack item、当前 eligible surface/incarnation 的 confirmed focus 后，才完成本 transaction 并更新 `FocusedActive`。`active_requested` 永远不是 confirmed focus；其他窗口按既有 focus policy 判为竞争或失败，不能按几何/AX chrome 改选身份。
6. 明确拒绝、稳定竞争或 focus budget 耗尽时，`Failed(PresentationUnconfirmed/PresentationRefused)`；保留 `active_before`、原生 confirmed focus 和最后 stable native frame。此时只允许该 transaction 的 `PresentationOnly` 失败处理，绝不调用 intent alignment/adoption。
7. transaction 期间拒绝新的 DeckStep、mode commit、额外 frame target 和 raise/focus，不形成队列。结束后本列从健康条件起重新等待 250 ms；其他列不受影响。

#### 可注入预算与 focus timeout

首版所有超时输入来自一个可注入的 `PresentationBudget`，测试使用虚拟时钟和更短值；生产默认必须与现有 frame/focus policy 保持一致，而不是另造一套“快速重试”：

```text
PresentationBudget {
  settle_quiet: 250 ms,

  frame_native_attempts: 3,
  frame_readback_offsets: [250 ms, 1 s, 5 s],

  focus_native_submissions: 1,
  focus_readback_offsets: [250 ms, 1 s, 5 s],
  focus_conflict_stability: 250 ms,
}
```

- frame 阶段最多 3 次 native attempt；每次 attempt 最多在 250 ms、1 s、5 s 三个相对 checkpoint 读取。retry 保持同一 `PresentationGeneration`，只递增该 window 的 attempt；attempt 之间没有额外指数 backoff，下一次 submission 由当前 attempt 的 5 s checkpoint 和剩余预算决定。预算耗尽仍无 stable target 时转 `Failed(PresentationUnconfirmed)`。
- focus 阶段在一次 generation 中最多提交 1 次 native raise/focus，并在提交后 250 ms、1 s、5 s 做 3 次 readback。它没有 timer-driven 的第二次 native submission，也没有 focus retry backoff；所谓 bounded retry 只是后续显式 generation，不是自动重复 AXRaise。
- focus 竞争必须由至少相隔 250 ms 的两次匹配 fresh observation 证明；单次其他 focus 不结束 transaction。单次无证据也不伪造成功。
- 提交前若 focus policy 因 application/Space/visibility 不可用而阻塞 native submission，这不消耗唯一 submission，也不启动 readback deadline；`TransactionPhase` 保持 `AwaitingFocus`，`PresentationSettlement` 保持 `Pending(FocusInFlight)`，并等待 eligibility/surface generation 变化。进入 `AwaitingFocus` 的 5 s deadline 只从实际 submission 起算。
- 5 s checkpoint 后仍未确认时，focus coordinator 的 `ActivationOutcome::Exhausted` 映射为 transaction `Failed(PresentationUnconfirmed)` 和列 `Blocked(PresentationUnconfirmed)`。它不把 `active_requested`、timeout 或假设的 z-order 写成 focus。
- 进入 `Blocked(PresentationUnconfirmed)` 后没有 timer retry。下列任一事件建立新 generation 后才能再次提交：用户明确重试/再次选择该 item、新的 authored layout edit 改变适用投影、participant/surface/incarnation 合法变化，或 viewport/constraint 从不可用恢复为可派生。相同 generation 不自动重放。
- late matching confirmed focus 即使晚于 5 s，也可以作为**新的普通 native observation**（不是旧 focus-request attempt 的完成）直接更新 `FocusedActive`；若 identity 仍匹配 expected item/surface/incarnation，则以 observation-only generation 把该列带到 `Settled`，无需再次写 native focus。late conflicting/unrelated focus 只更新观察，不解锁自动重试。

#### Selection 派生

- 列内有 confirmed focus 时，该列 selection 更新为对应 item；没有时保留该列 presentation-only 的 remembered selection。selection 不再是 focus/switch participant 时，按 stack 顺序选第一个 eligible item。
- `FocusedActive` 不反过来制造 focus；它只是全局 confirmed focus 在列结构上的投影。`ActivePresentation` 是列内 selection/completeness，不证明全局 focus。
- inactive item 保留在 selection 后面；切换只改变本地 presentation，并在显式 handoff 时 raise/focus，不创建缩略图、不 minimize、不 order-out。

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
- [ADR 0011](0011-realization-outcomes-and-alignment.md)：写入与读回决定 realization outcome；只有携带 `IntentAuthority::Authored` 且仍绑定失败 authored edit 的 round 才能进入 alignment。AxisFit 本身不取消该权限；`PresentationOnly` 发起的 Deck/raise/constraint-refresh 写入及其 readback/retry 不得借用该路径，读回失败也不等于 oversized。
- [ADR 0013](0013-space-handover-only-native-identity.md)：native tab 的跨表面连续性仍只由 Space handover 证明；Deck active 绑定 stack item，不绑定表面或几何。约束必须随 incarnation 失效。
- [ADR 0016](0016-native-fullscreen-is-a-window-fact.md)：fullscreen window 不属于 strip 或 Deck；退出 fullscreen 通过普通 admission 回来。
- [ADR 0022](0022-columns-are-vertically-scrollable-content-surfaces.md)：保留其 Stack 内容高度、per-column offset、focus continuity 与 Slack 规则；本 ADR 收窄其稳定溢出路径，稳定后可由 Deck 取代 Stack 的纵向滚动呈现。横向 [ADR 0017](0017-the-strip-is-a-scrollable-surface.md) 的 strip offset 不变。

## Implementation slices

本 ADR 不包含代码。按以下顺序拆分，且不得把首项和任何 native/Deck 接入合并：

1. **只做 pure AxisFit slice。** 在一个无 ECS `World`、无 Bevy system/resource/component、无 AppKit/WindowManager 的纯模块中实现并测试：
   - 单轴 `AxisProjectionOutcome` 的 `Fill`/`Slack`/`Oversized`/`Conflict`/`UnknownEvidence`/`Unrepresentable`；
   - 同一 item 多成员 per-axis merge；
   - padding 从 native 到 slot 的恰好一次 checked 换算；
   - `i64` 中点舍入、`i64::MAX` 附近加减、final frame conversion；
   - missing/malformed/unusable observation 只映射 `UnknownEvidence`；padding、slot/requested 和 checked arithmetic 失败只映射 `Unrepresentable`；
   - `KnownUnbounded` 不转成 `i64::MAX`，也不做无界加法；
   - 横纵轴独立。
   测试必须直接断言 `i64::MAX` 附近返回 `Unrepresentable` 而非钳到边界，并静态确认该模块没有 `saturating_add`。此 slice 不实现 summary、selection、Deck mode/geometry、frame write、raise/focus，也不接 ECS、AppKit 或 launchd。
2. **纯 presentation 模型与状态机。** 用 mock 值和虚拟时钟实现 `ColumnSelection`、`FocusedActive`、`ColumnPresentationSummary`、`ActivePresentation`、`PresentationSettlement`、`TransactionPhase`、generation 与取消表；不产生 native effect。最低测试矩阵：
   - 非焦点列 selection 无 focus handoff 可从 `Selecting` 到 `Settled`，且全局 focus 不变；
   - 一列处于 `AwaitingFocus` 时另一列仍可 `Settled`；
   - `PresentationSettlement::Pending(FrameInFlight)` 可在同一 generation 内 readback/retry，`PresentationSettlement::Pending(FocusInFlight)` 可完成 focus observation；
   - `PresentationSettlement::Blocked` 拒绝新写入，late readback 只更新 observation；
   - viewport/constraint/participant/incarnation/overview 输入使旧 generation 失效，late completion 不能完成新 generation；
   - frame/focus 预算耗尽进入正确 `PresentationUnconfirmed`，晚到的 matching focus 可无重写收束。
3. **intent/presentation 边界。** 实现 `IntentAuthority::{Authored, PresentationOnly}` 与独立的 `TargetDerivation`/`FrameWrite`，用类型/API 闸门而非调用顺序禁止错误写入；测试必须覆盖：
   - authored edit 经 AxisFit 后仍可进入 field-bound alignment；
   - `PresentationOnly` 发起的 Deck/raise/constraint-refresh 写入及其 readback/retry 调 alignment/adoption 编译失败或返回拒绝；
   - retry/readback 保持发出 write 的 authority，新 generation 必须重新授权；
   - external adoption 只从 observation ingress 创建 authored revision，不能由 frame readback 伪造。
4. Deck geometry projection：可适配 item 的 viewport 请求、max Slack、oversized item 顶部锚定、active completeness；先做纯 projection。
5. Deck input 与 raise/focus transaction：滚轮/热区归一化、participant 过滤、`request_focus`、`PresentationBudget` 注入、confirmed focus、失败保持和 250 ms 重置。
6. runtime 接入与诊断：gesture、constraint refresh、viewport、overview、native incarnation 和 frame readback；保持其他列与既有 layout realization 不受影响。
7. 真机验收：透明窗口、Mission Control/Exposé、AX 枚举、命中测试、z-order、native tabs、多显示器、user-minimized 与 fullscreen。在这些证据成立前保持首版边界。

## Consequences

- 宽高约束有了同一套可测试的纯分类，不会再因调用方向不同而把 Slack、Conflict 或读回失败误报为 Oversized。
- 合法但无法纵向排下的 stack 可以保留全部意图并自动进入 Deck，而不是依赖不可靠的离屏坐标或删除成员。
- 已溢出的 Stack 不再因 constraint unknown/conflict 继续提交；未知证据保持 `PresentationSettlement::Pending` 且不启动新 target，已知冲突或不可表示状态进入 `PresentationSettlement::Blocked` 并冻结新效果。
- 列内 selection 与全局 focus 解耦，背景列可独立 Settled；只有显式 focus handoff 才启动 raise/focus，不会因其他列未确认 focus 而死锁。
- `IntentAuthority` 独立于 AxisFit 传播，authored edit 保留 ADR 0011 alignment 权限，而 `PresentationOnly` 发起的写入及其 readback/retry 在类型/API 上禁止 adoption/weight alignment。
- Deck 派生写入、重试和读回不能改写 authored intent；真实 external resize 仍是 observation 驱动 intent 的唯一外部入口。
- 稳定后返回 Stack 仍恢复原策略；Deck 不需要成为持久化结构。
- 首版仍有透明窗口、Mission Control、AX 可访问性与 z-order 风险，不能把这些风险当作已解决。
