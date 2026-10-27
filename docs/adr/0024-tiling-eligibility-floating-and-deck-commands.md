# 以整屏资格判定窗口浮动，并用离散命令驱动 Deck

> **术语注记（2026-10-26）**：本文写于旧名时期，文中 `Deck` 现称 **Column Tabs**
> （代码前缀 `Tabs`），文中 `Tabs`（原生标签组）现称 **Native Tabs**。正文保留原词以保留
> 当时的决策与证据，术语映射见 [ADR 0026](0026-column-tabs-vs-native-tabs.md)；文中提到的
> `Column::NativeTabs` / `StackItem::NativeTabs` 标识符已由
> [ADR 0027](0027-logical-window-items.md) 移除——原生标签组现在是单个 `WindowItem`
> 的 backing 细节。

Status note: the edge-input portions below are superseded by
[ADR 0025](0025-visible-sliver-parking.md). Column, Stack, and Deck navigation
uses explicit commands or key bindings; screen-edge clicks always go to the
native window. The two-axis TooLarge rule and hard 100% width cap below are
amended by [ADR 0046](0046-horizontal-overflow-does-not-float.md): only minimum
height can float, and width overflow is carried by the strip.

Amended: [ADR 0032](0032-unknown-and-undeclared-native-size-evidence.md) adds the `Undeclared` native answer beside `Unknown`; the pending rule below keeps applying to `Unknown` only. Status: Accepted design（产品已确认），2026-10-25。本文记录已确认的运行时规则，但**尚未实现，也尚未完成真机验收**。它收窄并部分取代 [ADR 0023](0023-axis-fit-and-stack-deck-presentation.md) 中的 Deck-Oversized、oversized 入 Deck、列宽回退、Deck 对齐和输入默认值，具体包括 §5 的旧 width merge/列槽扩宽/strip-offset fallback，以及 §8 的“阈值首版不暴露给用户”。ADR 0023 的 AxisFit、Unknown/Conflict/Slack、PresentationOnly、合法内容溢出的 Deck-Fill、focus transaction 与“先 frame 后 focus”继续有效。

## Context

ADR 0023 把“窗口相对当前槽位放不下”和“窗口放不进整块可用屏幕”放在同一条 presentation 路径附近，导致三个产品问题：

1. 原生最小宽度大于当前列槽、但扩宽列后仍可放进屏幕的窗口，被当成可滚动内容；而真正大于整个 Display viewport 的窗口进入 Deck-Oversized，仍然被塞进列和 Deck。
2. 列宽以旧的作者意图为隐藏目标，而不是以当前实际宽度为唯一目标；约束放宽后可能无提示恢复旧宽度。
3. Deck 输入把修饰键滚轮、热区和阈值写死在 presentation 逻辑中，无法区分“用户显式绑定命令”和“Spool 内建猜测”。

最终产品规则是：不能平铺的窗口由系统和用户以浮动窗口管理，不进入任何列、Stack 或 Deck；Deck 只服务“每个 item 单独 fit，但 Stack 内容总高度超过 viewport”的合法溢出；Deck 导航只暴露离散 previous/next 命令，原始输入到命令的绑定属于配置层。

当前代码只有纯切片，不是上述 runtime 行为：

- `src/tiling_core.rs:20-27` 定义整块可用 Display viewport；`:29-87` 定义 merged evidence、tiling eligibility、sticky floating reason 和 tiling state；`:154-242` 实现资格判定和生命周期；`:261-358` 实现列宽与单轴居中。
- `src/axis_fit.rs:20-73` 区分 `Unknown`、`KnownUnbounded` 与 `Known { min, max }`，`:177-263` 合并成员 evidence 并执行 checked 换算。
- `src/deck.rs:26-33` 当前纯 presentation 只有 `Stack` 与 `DeckFill`；`:162-226` 从可信数值派生几何；`:228-273` 拒绝 TooLarge item；`:297-410` 实现严格大于 viewport 才 Deck、Deck item 请求 viewport，并分别水平/垂直居中。
- `src/deck_input.rs:30-118` 定义单列阈值配置并拒绝非有限或非正阈值；`:155-253` 每次调用最多产生一个 step；`:488-574` 的 selection planner 是可选择 `Clamp`/`Wrap` 的纯边界 API。产品 runtime 必须固定传 `Clamp`，`Wrap` 只能作为非产品纯 API 测试能力；配置层不得暴露 wrap 选项。
- `src/main.rs:18,26-27,42,44` 只把这些纯模块编入 crate；当前没有 ECS snapshot、AppKit frame/readback、FocusCoordinator、配置绑定或 Bar UI 接入。因此本文中的 API 名称、状态迁移落点和 UI 暴露均为 proposed design，不是 current fact。

## Decision

### 1. 资格、生命周期与浮动原因是三个层次

资格分类只回答“当前证据是否允许 tiling”，不是持久状态：

```text
TilingEligibility =
  Eligible
  | TooLarge(TooLargeAxis::Height)  // amended by ADR 0046
  | ConstraintConflict
  | ConstraintsUnknown
  | Unrepresentable

FloatingReason =
  TooLarge(TooLargeAxis::Height)  // amended by ADR 0046
  | ConstraintConflict
  | ConstraintsUnknown
  | OtherExistingFloatingReason
```

`Unknown` 与 `KnownUnbounded` 严格不同。`Unknown` 表示没有当前、可信的答案；`KnownUnbounded` 是 native 明确声明该轴无界。`min > max` 是 `ConstraintConflict`，不是“太大”；checked 算术或 frame 表示失败是 `Unrepresentable`，不得饱和或猜一个范围。

当前纯 `TilingState` 在 `src/tiling_core.rs:71-87` 使用 `NewWindow`、`PendingSize`、`Tiled`、`FloatingTooLarge`、`FloatingConstraintConflict` 与 `FloatingFitRecovered`。`FloatingReason` 在 `src/tiling_core.rs:62-69` 目前只携带 TooLarge 与 Conflict；runtime 落地时必须把 pending/floating 的 unknown 诊断映射到独立 `ConstraintsUnknown`，不能把它压进 TooLarge 或 `KnownUnbounded`。既有其他浮动原因保留自己的类型和来源，Bar/UI 不得把它们统一显示成“oversized”。

### 2. 太大窗口按完整 Display viewport 直接浮动

> **Amended by ADR 0046:** “too large” now means minimum **height** only;
> minimum width overflow stays tiled in a wider, horizontally scrollable column.

tiling 判定的 available region 是窗口所属 Display 的整个可用 viewport，即扣除菜单栏和 Dock 后的区域；不是当前列槽宽、不是当前列高、也不是 Stack 内容区域。`TilingViewport { width, height }` 的现有纯定义见 `src/tiling_core.rs:20-27`。

对每个 `StackItem`：

1. 调用方先对每个当前 native member/tab 做 checked padding 换算，并在可能返回 Unknown 的跨成员 merge 之前逐 member 检查已知 `min_height > viewport.height`。任一 member 已确认高度超过 viewport 时，整个 item 直接 `TooLarge(TooLargeAxis::Height)`；同轴 sibling 仍为 Unknown 也必须保留这条已知证据，不能把它吞成 Pending。宽度不参与这条 TooLarge 判定（ADR 0046）。
2. 上述前置扫描必须在局部 `min > max`/Unrepresentable 判定之后执行，保持 Conflict/Unrepresentable 的优先级；通过后才合并剩余证据。任一成员可容纳不能放行一个已确认超大的 sibling。
3. 确认已知高度 TooLarge 时，即使宽度轴 Unknown，也可确定 `TooLarge(TooLargeAxis::Height)`。宽度轴 Unknown 不改变已确认的高度结论。
4. 没有已知高度超大、但任一轴 Unknown 时才是 `ConstraintsUnknown`/pending；不得把 Unknown 猜成 unbounded。
5. 只有没有成员局部 Conflict/Unrepresentable 和已知高度超大证据时，才使用跨成员 merge 分类正常范围与 Unknown。逐 member 的已知高度检查已经实现，sibling Unknown 不再吞掉高度溢出。

高度 TooLarge item 不进入任何列、Stack 或 Deck，也不以 screenshot、minimize、order-out、隐藏 parking 等方式伪装可见。宽度 Overflow 不同：item 保持 tiled，列使用真实 `content_width` 并允许大于 viewport，由 strip 的横向滚动承接（ADR 0046）。浮动原因必须可供诊断和未来 Bar/UI 使用：`TooLarge(TooLargeAxis::Height)`、`ConstraintConflict`、`ConstraintsUnknown`，并与其他既有浮动原因保持区分。

### 3. 生命周期是 sticky floating，而不是每次证据变化自动重新入列

#### 3.1 新窗口

- 没有可信 size evidence 时，新窗口临时浮动并处于 `PendingSize`；不得立刻猜一个 frame 或先放入 Stack。
- 首次确认 `Eligible` 后，默认自动进入 Tiled。
- 首次确认高度 TooLarge 后进入 sticky `FloatingTooLarge(TooLargeAxis::Height)`。以后即使 Display 变大、native 限制变小或证据恢复 Eligible，也不自动回 tiling。宽度 Overflow 不进入这条 sticky 生命周期。
- 首次确认 Conflict 后进入 sticky `FloatingConstraintConflict`。

#### 3.2 已 Tiled 窗口

- 暂时变成 Unknown 时保持 Tiled 和最后一次 confirmed state；暂停依赖未知证据的新 effect，但不能因为缺信息把窗口踢出。
- 确认高度 TooLarge 或 Conflict 后退出 tiled membership，转为浮动。必须移除原 Stack membership，不制造 ghost slot 或保留占位；同列其他窗口正常 reflow。
- 如果该窗口是当前焦点窗口，强制转浮动后键盘焦点继续留在该实际窗口；列内 selection fallback、reflow 或其他列的 remembered selection 不得抢走 focus。之后的普通 raise/focus 仍需服从 FocusCoordinator 和各 ADR 的写权限。

#### 3.3 已浮动后的恢复

- 高度 TooLarge/Conflict 后尺寸恢复 Eligible，状态变为 `FloatingFitRecovered`，语义是“现在可平铺但仍浮动”；这不是 Tiled。
- 只有用户明确 retile 才尝试重新入列。
- explicit retile 成功时默认作为**新列**加入，不恢复旧 Stack 或旧成员顺序；失败时保留浮动原因和实际窗口，不造临时 frame。
- 当前纯模型已表达自动 eligible 新项、Tiled 遇 Unknown 保持、确认高度 TooLarge/Conflict 转 floating、恢复后只经 retile 入列以及失败保留状态，见 `src/tiling_core.rs:195-258`。membership 删除、焦点保持和 runtime reconcile 尚未实现。

### 4. 列宽只由当前获准 tiling 的内容决定

没有隐藏的旧 width intent。列的当前 actual width 是唯一目标；约束当前把它压到 600 后，即使以后约束放宽，也不能自动恢复到旧的 900。作者显式设置宽度或 full-width 命令必须产生新的实际目标。

对一列当前获准 tiling 的所有 item：

```text
lower = max(each item's merged min width)

if every item has a finite max:
  upper = max(each item's merged max width)
else if any item is KnownUnbounded:
  upper = viewport width
else:
  no guessed width

upper = max(lower, min(upper, viewport width))  // ADR 0046 soft cap
actual = clamp(current_actual, lower, upper)
full_width = upper
```

Unknown、Conflict 或 Unrepresentable 不产生猜测宽度；保留最后稳定布局并标记原因，不启动依赖该猜测的新 native effect。ADR 0046 后，宽度大于 viewport 的 eligible item 可以产生大于 viewport 的列 actual。

Alt+Enter/全宽命令把 actual 设为 `upper`，不是无条件 100%。例如 item max width 600、viewport 900 时，`full_width = 600`。单窗口 native max width 小于 column actual 时，窗口保持 max width 并在列内水平居中；等于可用宽度时铺满。

> **Amended by ADR 0046:** the final `upper = min(upper, viewport)` is now a
> soft cap, `upper = max(lower, min(content_or_cap, viewport))`. A native lower
> bound above the viewport raises `upper`/`full_width`/`actual`; it is not a
> conflict.

Stack 与 Deck 使用同一列宽规则。当前纯实现正是从 eligible item 的 horizontal evidence 计算 lower/upper 和 `actual = clamp(current, lower, upper)`，并把 `full_width` 固定为 upper，见 `src/tiling_core.rs:261-336`；`:338-358` 提供小于可用区域时居中的纯对齐。

### 5. 普通 Stack 高度使用 Flex

普通纵向列是 Flex：尽量按 `HeightPolicy` 和 item 权重填满整个列高度；单项受 native max 限制时，把剩余空间重新分配给仍可增长的 item。

- 不对整组窗口做垂直居中。
- 所有 item 都到达 max 后仍有剩余空间时，保持从上到下连续排列，把空白留在底部。
- Flex 只改变 presentation 的有效高度，不重写 `HeightPolicy`、成员关系或 authored weight。当前纯 slice 接收已经解析的 `requested_height`（`src/deck.rs:35-48`），而分配算法的 runtime 接入仍未实现；不能把纯输入字段误当成已完成的 Flex。

### 6. Deck 只承接合法内容溢出

Deck 的进入条件只有：所有 item 单独都 fit 整个 viewport，且 Stack 内容总高度严格大于 viewport。

- `stack_content_height == viewport` 仍是 Stack。
- 只有严格 `>` 才进入 Deck。
- 删除并取代 `Deck-Oversized`。TooLarge item 不进入 Deck，而是按第 2 节直接浮动。
- Deck 中每个 item 请求完整 viewport 高度；受 native max 限制时使用 max，不越过 max 填满。
- 每个轴独立居中：高度小于可用高度时在列内垂直居中，宽度小于列宽时水平居中；等于可用区域时自然铺满。旧的“所有 Deck item 共享同一个 top-left”被这条规则取代。
- 保留 max Slack，不跨过 max。不得引入 screenshot、minimize、order-out 等隐藏替代来“解决”视觉上的 Slack 或多表面。
- StackItem 的 `HeightPolicy`、weights 和 membership authored state 原样保留。Deck 不改 layout intent；`PresentationOnly` 的 frame、raise、focus 和失败处理仍遵守 ADR 0023/0011。
- 不制造任何负坐标 sliver 或占用 viewport 外的假 frame。

当前纯 geometry 已选择 `Stack` 当内容不超过 viewport、严格大于时选择 `DeckFill`（`src/deck.rs:297-321`），Deck item 使用 viewport height（`:350-358`），并分别使用 `centered_offset` 对齐 width/height（`:348`, `:370-380`, `:520-531`）。`DeckFill` 是当前实现的模式名；本文的“Deck”指同一合法溢出 presentation，不恢复 Deck-Oversized。

### 7. Deck 输入只暴露离散 previous/next 命令

Deck 切换 API 只暴露两个离散命令：

```text
DeckPrevious
DeckNext
```

命令目标可以是当前焦点列，也可以是 pointer 命中的 Deck 列。原始 roll、修饰键、阈值和“点击还是进入”不属于 Deck presentation 逻辑；配置层可把任意用户绑定映射到 previous/next，也可以完全不给滚轮绑定。屏幕边缘点击不映射到 Deck。

- 修饰键 + 滚动只是建议默认绑定，不是内建规则。没有配置绑定时，普通滚动不切 Deck、不抢焦点，并按既有 Stack/列行为处理。
- 垂直或水平导航只能由显式命令/键盘绑定发起；native window 的屏幕边缘点击不参与命令映射。
- 在 pointer-target Deck 列执行命令时，切换成功后该列置前并取得焦点。这是已确认选择；背景列仅更新本地 selection，不在没有请求时抢 focus。
- 连续滚动达到命令阈值的规则必须可配置：全局默认 threshold + per-binding override（override 替换该 binding 的默认值）；threshold 必须是有限且严格大于 0 的数值。当前 `VerticalInputConfig::new` 已有“非有限/非正拒绝”的纯校验（`src/deck_input.rs:72-108`），但全局/绑定覆盖层尚不存在。
- 每达到阈值最多发出一个 previous/next 命令，并保留低于安全余量的 remainder；不能让一次大 delta 跨过多个 item。安全余量必须小于 threshold，超出部分不得隐式生成后续命令。
- 方向反转清空累计；移动到另一列、切换 Deck 目标或松开触发快捷键都清空累计。快捷键松开之后，惯性滚动不得继续触发命令。
- transaction active、Mission Control/Exposé、当前列不是 Deck、没有 eligible item、或到达首尾时均为 no-op，不排队等待稍后执行。最终产品规则是绝对 no wrap，首尾都固定 `Clamp`；配置绑定和产品 runtime 不暴露 wrap。纯 selection planner 的 `Wrap` 仅用于非产品 API 测试，不是未来配置项，也不能从当前 `Clamp` 行为推断产品会支持 wrap。
- Deck 输入不写 Stack offset、`HeightPolicy`、weights、membership 或 authored width/height。

当前纯 normalizer 每次调用最多一个 step、方向反转清空 remainder（`src/deck_input.rs:155-253`）；selection planner 支持 `Clamp`/`Wrap` 两种纯边界，产品路径必须传 `Clamp`，并在边界返回诊断 no-op（`:488-574`）。但配置层必须拒绝/不提供 wrap，当前也还没有配置绑定的 command graph。

### 8. 稳定、快速确认与失败保持

constraint settle 仍为 250 ms。选择窗口或切 Deck item 后，先等待相关证据稳定，再产生 frame target；不能在 constraint settle 前写 frame、raise 或 focus。150 ms 等更短数字不是确认。

快速体验的确认顺序：

1. frame 写完成后，第一次确认所有相关 member 的位置都正确，就发布稳定 frame、置前并发起 focus；不等待 5 s 才给焦点。
2. 250 ms、1 s 与最终 checkpoint 继续在后台验证。`PresentationBudget` 当前默认 frame readback offsets 为 250 ms、1 s、5 s（`src/presentation.rs:818-853`）。
3. 当前纯 `ColumnPresentation` 会在所有 member 第一次 matching readback 到齐时 `publish_stable_frames` 并进入 focus handoff（`src/presentation.rs:1976-2065`, `:2333-2401`）。这证明 first-matching 语义存在于纯状态机，但还缺少 runtime probe-indexed quick-confirmation API，以及“快速发布后继续最终 checkpoint”的后台验证路径；不能把当前测试覆盖当作真机完成。
4. 后续最终检查失败时：不隐藏窗口、不突然回滚、不自动重试；保留最后可用画面与已确认 focus，记录/标记失败，等下一次用户操作或新 generation 再做决定。
5. 快速确认必须携带 probe index、write generation 和 surface/incarnation；late old readback 不能完成新 generation，也不能用旧 probe 的观测证明新帧。
6. 任何失败都不得修改 authored intent，不得 adoption、alignment、weight normalization 或 membership。

### 9. 多显示器与 Space 边界

第一版只处理 `ActiveDisplayMarker` 下的 active visible Space 的 Deck input/frame/focus 行为。其他 Display 即使有 Deck candidate 或诊断 snapshot，也不产生新的 Deck input、frame、raise 或 focus。

- TooLarge 判定使用窗口所属 Display 的 viewport；不能拿另一个 Display 或 active strip 的 viewport 代算。
- 第一版不承诺多 Display Deck 路由。
- 换 Display、Space 或 viewport 后重新评估资格和几何。
- 已经确认高度 TooLarge 的 sticky floating 规则仍适用：换到更大的 Display 也不自动 retile。
- 多 Display 的 pointer routing、per-display normalizer、layout query 和焦点策略是后续独立 slice，不在本 ADR 假装完成。

### 10. Supersedes / Relationship：与 ADR 0023 的关系

ADR 0024 明确收窄或取代 ADR 0023 的以下内容：

- `Deck-Oversized` 模式及“oversized item 仍进入 Deck、从顶部锚定”；
- ADR 0023 §5“横向回退不是第二种布局”中的旧 width aggregation/merge、把有效列槽扩宽到 item min、再用 `StripOffset` 查看 oversized item 的 fallback（原 `:196-201`）；
- ADR 0023 §8 中“Deck 进入/退出阈值属于内部边界，首版不暴露给用户”（原 `:375-380`）；Deck command threshold 改为可配置的全局默认 + per-binding override；
- ~~“单列/Stack 可超过 100% 并通过横向 scroll 查看超大 item”的一般回退~~（此条由 ADR 0046 恢复并收窄为**宽度**溢出：合法列宽可超过 viewport，由 strip 横向 scroll 查看）；
- “所有 Deck item 共享同一个 top-left”；
- 未配置修饰键的垂直 roll 自动切换 Deck；
- 把“相对当前槽 oversized”当成可继续 tiling presentation 的理由。

ADR 0023 继续有效：AxisFit 的 Fill/Slack/Oversized/Conflict 分类、Unknown 不等于 KnownUnbounded、PresentationOnly 与 authored authority 分离、Deck-Fill 对合法 Stack 内容溢出的作用、focus transaction、先 frame stable 后 focus、不伪造身份和不隐藏窗口。ADR 0022 的普通 Stack 内容面与 column offset 仍适用于 Stack；Deck 不写 Stack vertical offset。ADR 0017 的 strip horizontal offset 仍是列导航的独立机制，但不用于接管 TooLarge item。

## Proposed implementation slices

以下是设计落点，不是已实现事实；所有 AppKit/CoreGraphics effect 仍必须经主线程 `WindowApi`/existing manager seam，纯规则先测。

1. **Tiling eligibility/floating ingestion（pure + ECS adapter）。** ADR 0046 将这条规则收窄为高度轴：在合并证据前逐 member 检查 confirmed `min_height > viewport.height` short-circuit（保留 known height overflow，即使 sibling 同轴 Unknown），再由 `classify_tiling_eligibility` 与 `observe_tiling_state` 处理剩余证据；`FloatingReason::{TooLarge(TooLargeAxis::Height), ConstraintConflict, ConstraintsUnknown}` 的 runtime diagnostic mapping 已验证 TooLarge 不创建列/Stack membership。测试矩阵覆盖：同轴 known-too-large height + sibling Unknown → TooLarge；宽度 Unknown 不改变已知 height TooLarge；没有已知高度超大时才 Pending；Unknown/Unbounded/Conflict；sticky floating、Tiled unknown 保持、焦点不抢、移除 membership 后无 ghost slot、explicit retile 成功即新列、失败保留实际窗口。宽度 Overflow 保持 tiled，由 strip 横向滚动承接。
2. **Column width 与 Stack Flex。** 只从当前 eligible items 解析 lower/upper；清除 hidden old intent；实现 actual clamp、soft-cap upper、max-width 居中、Flex remaining-space redistribution 与底部 Slack。验收：压到 600 后不回到 900；全宽 600<viewport 900，lower>viewport 时 full width 至少为 lower；Unknown/Conflict/Unrepresentable 不产生猜测 target；Stack/Deck 共用列宽；所有 item 到 max 后仍从上到下排列。
3. **Deck geometry 与 presentation authority。** 仅在所有 item 各自 fit 且 content height 严格大于 viewport 时进入 `DeckFill`；所有 item 请求 viewport/max，width/height 独立居中；保留 StackItem authored state。验收：content==viewport 仍 Stack；TooLarge 被排除而不是进 Deck；max Slack 不越过；无 screenshot/minimize/order-out；Deck failure 的 frame/readback 不进入 alignment/adoption。
4. **命令绑定与输入生命周期。** 以 `DeckPrevious`/`DeckNext` 为唯一切换命令；配置层提供全局 + per-binding threshold 覆盖并校验 finite>0；运行时绑定 pointer/focus column target、方向反转、列移动、快捷键 release、惯性隔离和 no-op 不排队。验收：未绑定普通滚动不切 Deck；一次阈值最多一命令；屏幕边缘点击不触发 Deck 命令；pointer-target 成功后置前/聚焦；Mission Control/transaction active/边界 no-op；active Display 以外零 Deck effect。
5. **快速确认/final checkpoint 与真机验收。** 实现 probe-indexed 快速确认 API、后台 1 s/final checkpoint、late readback generation fence、失败保持 last usable frame + confirmed focus、不隐藏/不自动回滚/不自动 retry；再在真实桌面验收透明窗口、Mission Control、AX/z-order、native tabs、Space/Display 切换和 user-minimized/fullscreen。未完成这些证据前，ADR 与 runtime 文档必须继续标注“未实现、未真机验收”。

## Consequences

- 原生约束大于整个屏幕的窗口不会再被包装成可滚动列或 Deck 假象；用户看到的是系统/用户可管理的浮动窗口和可诊断的 sticky 原因。
- 列宽与 Stack/Deck 几何只依赖当前获准 tiling 的内容，未知证据不会被误当 unbounded，旧宽度也不会在约束放宽后幽灵恢复。
- 合法内容溢出仍有完整、可聚焦的 Deck presentation；所有窗口各自 fit 的要求消除了 oversized frame 和隐藏替代路径。
- Deck 输入由显式命令和配置绑定组成，普通滚动在未绑定时保持无副作用；阈值、惯性、方向反转和 transaction no-op 都可独立测试。
- 快速 focus 改善体验，但最终检查失败不会被粉饰成成功；last usable frame、confirmed focus 和 authored intent 的边界仍是后续实现与真机验收重点。
- 多 Display、透明窗口、AX 命中与 z-order 仍是未解决的首版边界，不能从本文的设计确认推断为已实现或已验收。

## References

- [ADR 0023: AxisFit 与 Stack/Deck presentation](0023-axis-fit-and-stack-deck-presentation.md)
- [ADR 0022: columns are vertically scrollable content surfaces](0022-columns-are-vertically-scrollable-content-surfaces.md)
- [ADR 0017: the strip is a scrollable surface](0017-the-strip-is-a-scrollable-surface.md)
- [Deck runtime integration research](../research/deck-runtime-integration-2026-10-25.md)
- `src/tiling_core.rs:20-358`, `src/axis_fit.rs:20-263`, `src/deck.rs:26-410`, `src/deck_input.rs:30-574`, `src/presentation.rs:818-853`, `src/presentation.rs:1976-2065`, `src/presentation.rs:2333-2401`, `src/main.rs:18-44`
