# 用统一轴适配派生 Stack 与 Deck presentation

Status: Accepted design, 2026-10-25. 本文只确定设计与实现边界；尚未实现，也未经完整真机验收。它部分收窄 [ADR 0022](0022-columns-are-vertically-scrollable-content-surfaces.md) 对“稳定溢出 stack 仍以纵向滚动呈现”的假设，但不删除其 Stack 内容面、offset 或焦点连续性模型。

## Context

宽度和高度目前都能观察原生最小/最大尺寸，也都会遇到三类不同事实：窗口能接受某个尺寸、布局允许的可用空间、以及写入后 macOS 实际读回的尺寸。把这些事实压成一个 `blocked`、`oversized` 或“无约束”布尔值，会混淆以下情况：

- 原生最小尺寸大于当前槽宽，但列仍可扩宽并由 strip 横向滚动；
- 原生最大尺寸小于可用空间，必须保留 Slack，不能为了填满而越过上限；
- 原生 `min > max`，这是矛盾约束，不是 oversized；
- 写入失败或读回不一致，这是 realization failure，不是尺寸分类；
- 一个 stack 的多个 native tab/window 必须同时满足所有成员，且横纵轴应各自判断。

纵向 stack 还会遇到 ADR 0022 已描述的合法溢出：每个 item 都能单独放进 viewport，但多个 item 的最小高度之和超过 viewport。继续把它们排成超出 viewport 的 stack，会让离屏窗口在真实 macOS 上以不可靠的方式被钳制；已有现场记录只证明了当前测试环境中的负坐标限制，不能外推为所有 macOS 或所有原生写入路径的行为。需要一种不删除布局意图、也不假装窗口完整可见的 presentation 回退。

## Decision

### 1. 一个纯轴投影 `AxisFit`

`AxisFit` 只接收已解析、可信的数值，不读 ECS、AppKit 或 WindowServer。横轴与纵轴使用同一函数；`available`、`native min/max`、`requested` 和 `effective` 必须处于同一坐标口径。

```text
A = available
R = requested
L = merged native minimum
U = merged native maximum

if L > U:                  Conflict
else if L > A:             Oversized
else if U < A:             Slack
else:                      Fill

effective =
  Conflict  => None
  Oversized => clamp(R, L, U)          // may exceed A
  Fill/Slack => clamp(R, L, min(U, A))
```

四个状态的含义是固定的：

| 状态 | 条件 | 含义 |
| --- | --- | --- |
| `Conflict` | `L > U` | 原生区间自身矛盾；不得提交一个猜测的 frame，也不得把它降级成 oversized |
| `Oversized` | `L <= U` 且 `L > A` | 可用范围小于原生下限；这是唯一产生 oversized 的条件 |
| `Slack` | `L <= U`、`L <= A` 且 `U < A` | 原生上限小于可用范围；有效尺寸不得越过 `U`，剩余空间可以留空 |
| `Fill` | `L <= A <= U` | 可用范围落在可行原生区间内；并不要求实际窗口必须填满可用范围 |

状态判定顺序固定为 `Conflict` → `Oversized` → `Slack` → `Fill`；这四者之前还有“约束证据是否可信”的门槛，之后才进入 realization。`Fill` 是“可填区间”，不是“强制铺满”。Deck 会把可适配 item 的 `requested` 设为完整 viewport，因此 Deck 中只有原生 `max < available` 才会留下 Slack；Stack 的 `requested` 仍由 `HeightPolicy` 或列宽意图决定。

`AxisFit` 不是 realization outcome。写入失败、读回缺失、读回值仍在动画中或读回值与 effective 不同，只能产生既有的 pending/failed/alignment 结果；它们不能反过来把某个轴标成 `Oversized`，也不能改写可信的原生约束证据或 authored size intent。

普通例子（数值均为 padded slot points，仅说明关系）：

| 场景 | 输入 | 结果 |
| --- | --- | --- |
| 列需要扩宽 | `A=800, R=800, L=1000, U=1400` | 轴结果 `Oversized`（horizontal），`effective=1000`；若 strip viewport 为 1400，则扩列并横向滚动，不是列级 Horizontal Oversized |
| 列被 max 收窄 | `A=900, R=900, L=500, U=700` | `Slack`，`effective=700`；保留 200 点空白，不越过 max |
| 原生区间矛盾 | `L=1000, U=900` | `Conflict`；不生成 effective frame |
| 两个 item 都能单独放下但 stack 放不下 | viewport `900`；两项 requested `450`、min 各 `600` | content `1200`；两项都不是 Vertical Oversized，稳定后进入 `Deck-Fill`，各请求 900 |
| Deck item 受 max 限制 | viewport `900`，item max `700` | Deck `Slack`，该 item 的有效高度为 700 |
| 单个 item 高于 viewport | viewport `900`，item min `1100` | `Deck-Oversized`；effective 至少 1100，active frame 顶部锚定并允许超出底部 |
| 写入/读回失败 | effective `900`，读回 `850` | realization failure；不得标成 Oversized，也不得改写 AxisFit |

### 2. 两轴的坐标与约束合并

所有比较都使用 padded slot 坐标，而不是原生内框或某个成员的当前 frame：

- **宽度**：`available` 是列在当前布局中的共同槽宽，即已解析 `WidthIntent` 的 slot 点数，不含列间额外 gap。slot 坐标已经采用 padded 口径，不再把列宽减去一次 padding；每个成员的 outer-frame min/max 用该成员自己的 `+ 2 * padding_h` 换入 slot 坐标，渲染时再从共同槽宽减回该成员的 padding。该列的 `requested` 与 `available` 使用同一个已解析 slot 值。它不是窗口内框宽度，也不是当前 observed frame 宽度。
- **高度**：`available` 是 column/deck viewport 可用于排列 padded item slot 的高度；每个成员的 outer-frame min/max 用该成员自己的 `+ 2 * padding_v` 换入同一坐标。Stack item 的 `requested` 来自 `HeightPolicy` 的份额分配；Deck 中可适配 item 的 `requested` 是完整 viewport 高度。

同一 stack item 可包含多个 native tab/window。它们共享一个布局位置，因此必须同时满足每个成员：

```text
item.min[axis] = max(member.min[axis] for every participant)
item.max[axis] = min(member.max[axis] for every participant)
```

横轴与纵轴独立合并、独立调用 `AxisFit`，结果记录在：

```text
OversizedAxes { horizontal: bool, vertical: bool }
```

不得用一个标量 `oversized` 代替两轴结果。一个 item 可以只在一个轴 Oversized，或两轴皆是。`OversizedAxes` 记录的是 item 相对当前 available 的原始轴结果，不等于最终列级 `Horizontal Oversized`。列宽是整列共享约束，因此还要把所有列内 participant 的宽度区间再按同样规则合并一次；只有扩宽后的单个列仍大于整个 strip viewport，才产生列级 `Horizontal Oversized`。

只有可信的已知区间参与 `AxisFit`。读取失败是未知，不是 `min=0` 或 `max=∞` 的证据；若有上次可信观察则保留它，否则该轴处于 constraint pending，不能派生 Deck、不能提交猜测 frame。显式不支持、离散或耦合约束不属于这个区间模型，必须作为 blocked/unsupported realization 处理，不能伪造一个区间。若某个成员未知而其他成员已知，也不能悄悄把未知成员当作无约束。

### 3. 列 presentation 的派生规则

presentation mode 是 `LayoutStrip`、viewport、参与者和可信约束的纯派生结果，不写回布局结构。先按原策略计算 Stack item 的 requested/effective heights，再求：

```text
stack_content_height = sum(effective vertical sizes of participating stack items)
```

presentation 的选择优先级是：未知/Conflict 门槛 → `Deck-Oversized` → `Deck-Fill` → `Stack`。

| 稳定时条件 | 模式 | 几何规则 |
| --- | --- | --- |
| `stack_content_height <= viewport` 且无 Conflict | `Stack` | 保留原 stack 顺序与高度策略；可能因 max 留下纵向 Slack |
| 内容超过 viewport，且每个参与者都没有 Vertical Oversized | `Deck-Fill` | 每个可适配 item 请求同一完整 viewport 区域；受 max 限制时使用 max 并留下 Slack |
| 任一参与者 `native min height > viewport` | `Deck-Oversized` | 可适配 item 仍请求 viewport；oversized item 以原生下限为目标并锚定顶部，明确显示不完整 |

`Deck-Fill` 是规范名；没有 max 限制时也可描述为 Deck-Full。stack 内容溢出本身不是 Vertical Oversized：它只是选择 Deck-Fill 的原因。Vertical Oversized 必须由单个 item 的 `min > viewport` 证明。`Deck-Oversized` 同时是“当前 active 不完整”的明确状态，不是把该事实藏进普通 Deck 或报成布局失败。

Deck 中所有可适配 item 共享同一 top-left origin 和 viewport 高度请求。若某个 item 的 native max 小于 viewport，它的有效尺寸停在 max，不为了覆盖其他窗口而越过 max。若当前 active item 是 oversized，它的 frame 从 viewport 顶部开始，并可以延伸到 viewport 下方；UI 与诊断必须承认它没有完整显示。不得制造负坐标 sliver、隐藏 parking、截图缩略图或 minimize 替代品来伪装完整可见。

### 4. 横向回退不是第二种布局

宽度也走同一个 `AxisFit`，但横向没有 Deck 模式：

1. 当列合并后的 `min width > 当前可用槽宽` 时，先扩宽有效列槽至 `min width`，由 `StripOffset` 横向滚动来查看；这仍是正常 strip 内容，不是 Horizontal Oversized。
2. 只有单个有效列宽大于整个 strip viewport 时，才标该列为 Horizontal Oversized。多个正常列宽之和大于 viewport 是普通横向滚动，不是 Horizontal Oversized。
3. 原生 `max width` 小于可用槽宽时保留 Slack，有效宽度不得越过 max；不得为了铺满 strip 而把窗口拉宽。
4. 横向 oversized 时锚定列的前缘，允许通过 strip offset 查看其余部分；不得伪造可完整容纳的 frame。

横纵轴结果互不覆盖：Horizontal Oversized 不自动触发 Vertical Deck，Vertical Deck-Oversized 也不自动把列宽标成 Horizontal Oversized。

### 5. Deck 不改变布局意图

Deck 是 presentation mode，不是新的 `ColumnKind`、native tab group 或布局 mutation：

- 不删除、重排或扁平化 `StackItemSet`；
- 不改变 stack membership、item identity 或 native-tab 选择；
- 不重置 `Balanced`/`Custom`、原始权重、`WidthIntent`、`HeightPolicy` 或 authored height shares；
- 不修改 Space membership、floating/fullscreen 事实；
- Deck 切换只改变派生 presentation、窗口 frame 请求与 raise/focus 顺序。

当稳定后的 Stack 重新排得下时，必须恢复 `Stack` 和原策略。Deck 使用期间的 `Column Scroll Offset` 不会被删除；退出 Deck 后按新 content 与 viewport 重新 clamp。Deck 本身不使用 Stack 的纵向 offset 来制造隐藏窗口。

### 6. Deck 切换稳定性

presentation mode 可以连续计算，但只能在一个稳定点提交：

- 不处于 `ColumnScrolling` 或窗口 geometry gesture；
- 没有未完成的布局结构编辑、viewport 改变或可信 constraint 更新；
- 没有尚未 settle 的 focus/reveal 事务；
- 上述条件连续保持 **250 ms**（初始工程值，需真机验证，不是已测事实）。

为避免在滚轮每个 tick 反复切换，使用滞回：

- 进入 Deck：稳定点仍有任意正的 `stack_content_height > viewport`；任一 Vertical Oversized 在 constraint settle 后也进入 Deck-Oversized；
- 退出 Deck 回到 Stack：没有 Vertical Oversized，且 `viewport - stack_content_height >= max(24 pt, 2% viewport height)`，形成退出死区；
- constraint 读取失败、viewport 暂时未知或处于动画中时，保持当前已提交模式，不因一次坏样本切换；
- 这些阈值属于 presentation policy 的内部边界，首版不暴露为用户配置；以后若要配置，也只能暴露带安全下限的 enter/exit/settle 参数，不能让滚动 delta 直接驱动模式。

阈值的具体数值是待验收的策略默认值。它们必须由纯状态机测试覆盖，不能在滚轮 handler 或每帧 geometry writer 中临时决定。

### 7. Deck 中的 active、inactive 与 focus

每个 Deck 只有一个 active item。首版规则：

- 列内有 confirmed focus 时，active 必须是对应的 stack item；列内没有 focus 时，保留 presentation-only 的 last-active memory（不持久化、不是布局意图），memory 不再 eligible 时按 stack 顺序选第一个 participant。active presentation 不反过来制造 focus；
- inactive item 保留在 active 后面；可适配 item 使用相同的 viewport 请求和同一起点，oversized inactive item 仍以原生下限锚定顶部并留在 active 后面。切换 active 只改变 raise/focus，不创建缩略图、不 minimize、不 order-out；
- 可适配 item 的 max 限制仍可让它小于 viewport，因此 active 不保证遮住所有背景；这是必须暴露的视觉边界；
- `focused item` 必须是 active item。显式 focus/reveal 的目标先切换 Deck active intent，再提交 raise/focus；不得先 raise 旧的 active；
- active intent 与已确认 focus 分开记录。切换或 raise 失败时报告 realization/activation failure，不能把未确认目标写成已聚焦；
- native tab 选择变化仍属于同一 stack item。只有 [ADR 0013](0013-space-handover-only-native-identity.md) 的 Space handover 能跨表面保持该 item 的身份；Deck 不从 tab 标题、几何或 AX chrome 猜身份。

focus 继承按以下优先级：

1. 显式且 eligible 的 focus/reveal 目标；
2. 已确认 focus 所在、仍在当前列 participants 中的 stack item；
3. 同一 Space 的 focus memory；仅当目标属于当前列且仍 eligible 时采用；
4. 按现有 stack 顺序与最近一次导航方向确定的下一个 eligible item；没有方向时先向下、再向上；
5. 若当前列没有 eligible item，交给既有跨列/Space focus 继承规则。

优先级中的 native tab、fullscreen、floating、user-minimized 处理如下：

| 事实 | Deck 行为 |
| --- | --- |
| native tab 切换 | 同一 stack item 仍 active；只更新该 item 的当前 native control target，不切换 Deck item |
| Native Fullscreen | 按 ADR 0016 离开 strip，不是 Deck participant；恢复时走普通 admission，不借用旧 Deck active |
| Floating | 不参与 Deck；显式 focus 仍走 floating layer，不把浮动窗口塞进 Deck |
| 用户/应用最小化 | 保留身份与布局成员，但不作为 participant；不得为了 Deck 自动 unminimize，focus 继承跳过它 |
| 不可用或隐藏 | 保留成员与意图，跳过 presentation/focus；unknown 不等于被删除 |

### 8. 第一版边界与已知风险

第一版只使用普通窗口 geometry 与 raise/focus。不得引入截图缩略图、minimize fallback、window-level order-out，或依赖未确认的私有 AX 能力。

以下是必须通过真机验收的风险，不能先写成保证：

- **透明/半透明窗口**：inactive Deck 窗口可能透过 active 窗口可见，不能承诺视觉上只看到一个 item；
- **Mission Control / Exposé**：系统可能把每个 Deck 成员当成独立窗口展示，重叠与命名空间行为未验证；
- **AX 与辅助功能**：inactive 窗口仍可能被 AX 树、窗口列表、辅助功能导航或应用切换器读到；Spool 自己的“active”不等于系统只暴露 active；
- **z-order 与命中测试**：`AXRaise` 可能同时改变应用的 key/main window，且不保证全局 z-order；透明窗口、max Slack 或 oversized 背景可能露出并可被点击；
- **相同尺寸请求**：不同 app 可能拒绝完全相同的 frame、使用动画中的中间值或返回不一致的读回；这些只能是 realization failure，不能反推 AxisFit；
- **原生 tab/多窗口**：一个 stack item 的多个成员必须整组满足约束；不能 hide 整个 application，也不能把一次 tab 选择当成新 stack item。

当前证据只覆盖特定 macOS 版本上的负坐标钳制观察，且当时正常 frame commit 仍被 `UnsupportedConstraint` 挡住；[现场记录](../reviews/stack-vertical-offscreen-clamping-2026-10-25.md)不能证明 Deck 已在真实桌面实现或通过。

### 9. 与其他 ADR 的关系

- [ADR 0006](0006-declarative-state-driven-window-management.md)：`AxisFit`、`Deck` 和 `OversizedAxes` 都是派生的 presentation/effect 目标，不是新的布局 intent 源。可见性限制不能删除已接受的 layout edit。
- [ADR 0007](0007-explicit-intent-ownership-and-realization.md)：原生约束产生 effective size，但不覆盖 `WidthIntent`、height policy、weights 或 stack membership。
- [ADR 0011](0011-realization-outcomes-and-alignment.md)：写入与读回决定 realization outcome；读回失败不等于 oversized，约束 blocked 也不等于平台永久不支持。
- [ADR 0013](0013-space-handover-only-native-identity.md)：native tab 的跨表面连续性仍只由 Space handover 证明；Deck active 绑定 stack item，不绑定表面或几何。
- [ADR 0016](0016-native-fullscreen-is-a-window-fact.md)：fullscreen window 不属于 strip 或 Deck；退出 fullscreen 通过普通 admission 回来。
- [ADR 0022](0022-columns-are-vertically-scrollable-content-surfaces.md)：保留其 Stack 内容高度、per-column offset、focus continuity 与 Slack 规则；本 ADR 收窄其稳定溢出路径，稳定后可由 Deck 取代 Stack 的纵向滚动呈现。横向 [ADR 0017](0017-the-strip-is-a-scrollable-surface.md) 的 strip offset 不变。

## Implementation slices

本 ADR 不包含代码。建议按以下顺序拆分：

1. 纯 `AxisFit`、constraint merge、padding conversion 与 `OversizedAxes`，覆盖 Fill/Slack/Oversized/Conflict、未知约束和双轴独立。
2. 纯 column presentation 派生与 Stack/Deck 决策表，使用 mock constraints/viewport；验证 Deck 不修改 stack membership 或策略。
3. Deck geometry projection：可适配 item 的 viewport 请求、max Slack、oversized item 的顶部锚定与不完整状态。
4. focus/reveal/raise 事务：active intent、confirmed focus、native tab/fullscreen/floating/user-minimized 优先级。
5. 稳定点与滞回状态机接入 gesture、constraint refresh 和 viewport 变化；增加切换频率诊断。
6. 真机验收：透明窗口、Mission Control/Exposé、AX 枚举、命中测试、z-order、native tabs、多显示器、user-minimized 与 fullscreen；在这些证据成立前保持首版边界。

## Consequences

- 宽高约束有了同一套可测试的纯分类，不会再因调用方向不同而把 Slack、Conflict 或读回失败误报为 Oversized。
- 合法但无法纵向排下的 stack 可以保留全部意图并自动进入 Deck，而不是依赖不可靠的离屏坐标或删除成员。
- 稳定后返回 Stack 仍恢复原策略；Deck 不需要成为持久化结构。
- 首版仍有透明窗口、Mission Control、AX 可访问性与 z-order 风险，不能把这些风险当作已解决。
