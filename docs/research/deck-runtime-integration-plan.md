# Deck runtime 接入落地方案

状态：设计方案，基于 `main@3d4427226b11a0279845af6c50ee1912cadb69f4`，2026-10-25。本文只做研究/设计，尚未实现，也尚未进行真机验收。本文不把 ADR 0023 或当前纯切片当成 runtime 已存在；`src/axis_fit.rs`、`src/presentation.rs`、`src/deck.rs`、`src/deck_input.rs` 目前都由 `src/main.rs:18,26-27,42` 编入 crate，但没有 ECS、AppKit 或窗口写入接入。

## 0. 结论与边界

1. **保留现有 authored layout 路径。** `LayoutStrip` 仍拥有每个 Native Space 的列、StackItem、宽度/高度 intent；Deck 只读它，不修改宽度、高度策略、权重、成员关系或 Native Space 成员关系。ADR 0023 已明确 Deck/raise/focus 是 `PresentationOnly`，且不能进入 alignment/adoption（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:205-247`, `:481-488`）。
2. **新增每 Space 的 presentation 所有者。** 每个持有 `LayoutStrip` 的实体同时持有 `DeckPresentationSet`；其中按 `ColumnId` 保存一个 `ColumnPresentation` 及其证据 witness。状态天然绑定 `WorkspaceId`/Native Space 和该 strip 的父 Display，不放进全局单例，也不跨 Display/Space 共享。
3. **先纯计算、后 native effect。** 第一阶段只生成只读 `DeckSnapshot`、更新诊断和 Bar 标记；不写 `DesiredWindowFrame`、`PresentedWindowFrame`、`StripOffset`、`FocusCoordinator`，不调用 raise/focus/set-frame。只有 `DeckRuntimeMode::Enabled` 且 effect gate 为 Ready 时才创建 target transaction。
4. **Deck 不沿用普通 authored frame commit 的失败解释。** 普通 `DesiredWindowFrame -> PresentedWindowFrame -> commit_window_frame` 最终会把 frame round 绑定到 layout intent（`src/ecs/systems.rs:1379-1455`, `src/ecs/reconcile.rs:347-419`），失败可进入 alignment。Deck frame write 必须走 `PresentationOnly` 专用提交器；类型闸门之外还要在调度和调用图上隔离，否则一个运行时分支就足以误触 alignment。
5. **复用，而不是复制，既有 FocusCoordinator。** Deck 在所有相关 member frame 稳定后，才通过现有 explicit focus trigger 请求一次 raise/focus；只从 `FocusCoordinator` 的 confirmed/untracked/unknown 与 activation outcome 收束 transaction。不得直接调用 `WindowApi::focus_with_raise`。
6. **首版不承诺只显示一个视觉表面。** 透明窗口、AX 可访问性、z-order、Mission Control 和命中测试仍是真机风险；首版只用普通 geometry + raise/focus，不引入 screenshot、minimize、window order-out、跨表面身份匹配或几何身份推断（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:466-479`）。

## 1. 当前代码事实与接入缺口

### 1.1 已有可复用能力

| 能力 | 当前事实 | 可复用部分 |
| --- | --- | --- |
| Space/Layout | `LayoutStrip` 以 `WorkspaceId`、`Column`、`ColumnState` 表达布局；每个 strip 一个 Native Space，`NativeSpace` 是 strip 组件（`src/ecs/layout.rs:893-925`, `src/ecs/native_space.rs:36-59`, `:1885-1897`） | Space 归属、ColumnId/StackItemId、结构 revision、当前 viewport |
| Width/Height intent | `WidthIntent`、`HeightPolicy`、`StackItemState` 保持 authored intent；native range 只进入约束（`src/ecs/layout_intent.rs:22-70`, `src/ecs/height_intent.rs:21-44`） | 原始 requested/effective 高度、列槽宽和诊断 |
| Native constraints | `NativeWindowSizeRange::{Unknown,KnownUnbounded,Known}` 每窗口一份；首次读取和 2 秒刷新在 `src/ecs/triggers.rs:1532-1549` 与 `src/ecs/layout.rs:324-373` | 读取生命周期、`KnownUnbounded` 与 missing/unusable 的区分原则 |
| Padding | WindowApi 的 frame 是 padded frame；`native_frame`/`native_size`/`native_origin` 是唯一转换（`src/manager/padding.rs:1-76`） | 每个 member 只做一次 `2 * padding` 的 slot 换算 |
| AxisFit | `project_axis`、按成员转换、axis merge 和 `i64` 边界已实现（`src/axis_fit.rs:177-297`, `:299-367`） | Deck 的 width/height 分类与 effective（不重写 intent） |
| Deck geometry | `derive_column_geometry` 从信任的 slot 值派生 Stack/Deck-Fill/Deck-Oversized、active completeness 与 projection chain（`src/deck.rs:155-216`） | 唯一 Deck 几何派生入口 |
| Presentation | `ColumnPresentation` 已建模 selection、settlement、transaction、generation、frame/focus budget、late completion 与 PresentationOnly 闸门（`src/presentation.rs:1303-1360`, `:1696-1804`, `:1900-2330`） | 每列状态机；不要新写第二套状态机 |
| Deck input | `VerticalInputNormalizer`、`DeckSelectionPlan`、`DeckTargetRequest` 已实现（`src/deck_input.rs:155-245`, `:488-574`） | wheel/hotzone 归一化、selection 过滤、request_focus 位 |
| Focus | `FocusCoordinator` 已拥有 requested/confirmed/activation version、单次 native submission 和 250 ms/1 s/5 s readback（`src/ecs/focus.rs:321-370`, `:1044-1189`; `src/ecs/focus/activation.rs:9-135`） | Deck focus handoff 的唯一 native focus owner |
| Frame API | `WindowApi::{is_presenting,set_frame,update_frame}` 与 `ObservedWindowFrame` 已存在（`src/manager/windows.rs:162-231`, `:1388-1448`; `src/ecs.rs:501-508`） | Deck 精确 set-frame、AX readback、物理 frame 观察 |
| Mission Control | `MissionControlActive` 已是 Resource（`src/ecs.rs:689-691`）；scroll/hotzone 已在该状态关闭（`src/ecs/scroll.rs:45-61`, `src/ecs/mouse.rs:42-65`） | effect gate 的 overview 输入 |
| Query/Inspect/Bar | `spool space layout inspect` 已有 column/height/scroll row（`src/inspection/spool.rs:209-227`）；Bar 从 ECS snapshot 构建（`src/bar/state.rs:43-79`） | 追加 presentation 诊断字段与诊断标记 |

### 1.2 读写 API 的准确边界

当前没有名为 `TargetFrame` 的类型。可编辑 layout 的目标帧由 `Windows::target_frame()` 从 `DesiredWindowFrame`（优先）或 `Position`/`Bounds` 推导；`DesiredWindowFrame` 是 layout 的最终派生目标，`PresentedWindowFrame` 是唯一普通 commit 输入，`ObservedWindowFrame` 才是物理读回（`src/ecs/params.rs:523-564`; `src/ecs/window_frame.rs:17-35`）。`WindowManager` 是 session-level API Resource；单窗口 `set_frame/reposition/resize/focus/raise` 在 `WindowApi`，由 `Window` 组件持有（`src/manager/windows.rs:162-235`）。Deck runtime 必须通过这两个既有 abstraction，不直接调用 AX/AppKit。

### 1.3 直接照搬会出错的地方

1. **Native range 没有 surface/incarnation witness。** `NativeWindowSizeRange` 只有 `Unknown/KnownUnbounded/Known`（`src/ecs.rs:473-486`）。窗口 handover 后同一 entity 可能换 incarnation，旧 range 若还在组件上会被错误沿用。ADR 0023 要求证据绑定 `WinID + WindowIncarnation + NativeSpace`（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:122-128`）。
2. **Height 约束聚合会吞掉 Unknown/Unbounded。** `sync_stack_height_constraints` 对非 `Known` 直接 `continue`，聚合结果 `None` 又会被现有 height projector 当成无约束（`src/ecs/layout.rs:434-479`; `src/ecs/height_intent.rs:231-238`）。这不能用于 Deck：任一 constraint participant 未知都必须使整列 `Pending(NativeEvidenceUnknown)`，不能降级成 unbounded（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:38-49`, `:394-401`）。
3. **现有 column scroll 会接管垂直输入。** `scroll_strip` 先命中指针下窗口，若列内容溢出就写 `ColumnState.scroll_offset_y` 并可能继承 focus（`src/ecs/scroll.rs:343-457`, `:512-623`）。Deck 模式必须分流为 DeckStep，不能同时写 Stack offset（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:403-413`）。
4. **Hotzone 只认识 Stack 邻项。** `hotzone_click_trigger` 的 Top/Bottom 使用 `LayoutStrip::vertical_neighbour` 并触发 focus（`src/ecs/mouse.rs:69-123`）。Deck 中对上/下热区要改为纯 Deck selection，而左右保持既有列导航。
5. **普通 commit 会把 Deck frame failure 误当 authored realization failure。** `commit_window_frames` 调用 `sync.bind_frame_intent`，并在 mismatch/failed round 上让 reconcile 进入 alignment（`src/ecs/systems.rs:1424-1455`, `src/ecs/reconcile.rs:1862-2005`）。Deck 写必须有自己的 authority-bearing path，不能只靠“调用顺序正确”。
6. **`mark_native_evidence_unknown` 与 ADR generation 规则有冲突。** 该纯方法会推进 generation（`src/presentation.rs:1664-1694`），但 ADR 0023 对临时 constraint unknown 要求保留现有 generation、不可完成 candidate（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:317-323`）。运行时需要新增不推进 generation 的 pending-state API，或明确修订纯模型；不能悄悄选一种。
7. **纯类型没有原生执行所需的读出请求。** `PresentationEffect` 能给出 frame retry 和 focus submission（`src/presentation.rs:763-794`），但没有 “现在该做一次 250 ms/1 s/5 s native readback” 的 effect；`FrameWriteResult` 也只有 `Applied|Refused`（`src/presentation.rs:613-620`）。AX 暂时失败的“可能已部分写入”需要 `Uncertain`/等价结果，否则既不能如实记为 accepted，也无法继续 readback。
8. **ID 域形状不一致。** ECS `ColumnId` 是 `u64`（`src/ecs/layout_intent.rs:9-19`），纯 presentation 的 `ColumnId` 是 `u32`（`src/presentation.rs:23-25`）；`WindowKey` 是 `u64`（`src/presentation.rs:31-33`），native `WinID` 是 `i32`（`src/platform.rs:46-47`）。接入前应把纯模型的 ID 形状对齐原生域，或在唯一 adapter 中做 checked conversion；禁止截断或 sign-extension。
9. **FocusCoordinator 没有结构化 ack 给 Deck 用。** 目前只可从 JSON diagnostics 读到 `attempted/outcome`（`src/ecs/focus/activation.rs:59-82`），不适合作为状态机输入。需要 crate-private typed snapshot，而不是解析 JSON。
10. **Bar 当前不显示 presentation 状态。** `BarColumn` 只有 kind/selected/windows（`src/bar/model.rs:79-103`），`BarStateParams::project_windows` 从条带与 focus 重建（`src/bar/state.rs:82-150`）。诊断阶段可增加内部字段，但不能用它改变布局决策。

## 2. 目标架构：一个布局层，一个 presentation 层，一个 focus 层

```mermaid
flowchart LR
    A[NativeWindowSizeRange + WindowKey/incarnation/space] --> B[Deck constraint adapter]
    L[LayoutStrip + ColumnState + HeightPolicy + participants] --> C[Deck snapshot builder]
    B --> C
    C --> D[AxisFit / Deck geometry pure values]
    D --> E[SpaceDeckRuntime per strip]
    I[scroll/hotzone] --> F[Deck input planner]
    F --> E
    G[FocusCoordinator] --> E
    E -->|PresentationOnly FrameWrite| H[Deck frame executor]
    H -->|set_frame / update_frame| N[macOS Window API]
    N --> O[ObservedWindowFrame]
    O --> E
    E -->|all frames stable, request_focus| Q[existing FocusWindow trigger]
    Q --> G
```

### 2.1 状态所有者

| 状态 | 所有者 | 生命周期 |
| --- | --- | --- |
| authored layout/intent | strip 实体上的 `LayoutStrip` / `ColumnState` / `StackItemState` | 既有规则；Deck 只读 |
| 每个 Space 的 Deck 状态 | strip 实体上的 `DeckPresentationSet` | 与 strip 同生共死；detach 后保留，reparent/display 变化只失效 generation |
| 每列状态机 | `DeckPresentationSet.columns[ColumnId].presentation: ColumnPresentation` | 列存在期间保留 selection memory；列删除/split 后由新 `ColumnId` 建新项 |
| 每列已发布几何/滞回 | 同一 binding 的 `committed: Option<DeckCommittedGeometry>` | 只由稳定点更新；不写回 layout |
| wheel remainder | 同一 binding 的 `normalizer: Option<VerticalInputNormalizer>` | 只服务当前 Deck 模式；离开 Deck/列丢失/display reconnect 时清空 |
| generation witness | 同一 binding 的 `witness` | 保存 viewport、display、structure、participant、incarnation、constraint revision；不等则失效 |
| Deck 写入票据 | 每个受控 window 上的 `DeckWindowLease` / `DeckWriteTicket` | 与当前 column/generation 绑定；Blocked 时保留 lease 以冻结新效果，不写回退 frame |
| 全局 confirmed focus | 现有 `FocusCoordinator` Resource | 不复制；Deck 只读 snapshot |
| Mission Control / display topology | 现有 `MissionControlActive` / `NativeTopology` Resource | effect eligibility 输入，不成为列状态 |
| `DeckRuntimeMode` | 单一 Resource（由配置构造） | `Off|Diagnostic|Enabled`；默认 `Off`，详见 §8 |
| 本 tick 的 snapshot batch / effect queue / hit-test result | system-local `Local` | 只活一次 system run，不能保存 generation、timer、selection 或 last stable；跨 tick 的东西必须回到上面的 component/resource |
| AxisFit / geometry / projection chain | 纯值 | 来自已信任输入，不持有 ECS/native 状态，也不直接产生 effect |

建议的数据形状：

```text
DeckPresentationSet {                 // Component on LayoutStrip entity
  space: WorkspaceId,                 // must equal NativeSpace.id / strip.id
  columns: BTreeMap<layout::ColumnId, DeckColumnRuntime>,
  last_topology_generation: u64,
  last_mode: DeckRuntimeMode,
}

DeckColumnRuntime {
  presentation: presentation::ColumnPresentation,
  witness: ColumnWitness,
  committed: Option<DeckCommittedGeometry>,
  normalizer: Option<VerticalInputNormalizer>,
}

ColumnWitness {
  strip_entity, display_id, viewport: IRect, topology_generation,
  structure_revision, width_intent_revision, height_revision,
  participant_set_hash, mode_input_hash,
  members: Vec<MemberWitness>,         // entity + WindowKey + incarnation + NativeSpace + StackItemId
  constraints: Vec<ItemConstraintWitness>,
}
```

`DeckPresentationSet` 放在 strip 实体而不是 window 或全局 Resource，有三个直接好处：一个 Native Space 恰有一个 strip；detach/reconnect 时可以选择保留状态；两个 Display 同时存在时无论 ColumnId 是否偶然相同都不会共享 presentation。`ColumnId` 在 strip 内部唯一，不能只用 StackItemId 作为列级键。

### 2.2 每列 generation 的生命周期

以下变化只能使**本列**的旧 generation 失效，并从健康状态重新开始完整的 250 ms：

- `ColumnId` 对应列被删除后重建、StackItem cohort 被 split，或 `StackItemId` 不再存在；新列用 `ColumnPresentation::new`。
- stack membership/order、`WidthIntent`、`HeightPolicy`、weight、structure revision 或 authored resolved slot 改变（ADR 0023 的固定列表见 `docs/adr/0023-axis-fit-and-stack-deck-presentation.md:354-361`）。
- viewport 的 identity/extent、父 Display、detach/reconnect 或 Native Space 可见性改变。
- 任一 constraint participant 的 `WindowKey`、incarnation、NativeSpace、成员集合或 trusted range 改变；未知到已知、已知值变化、变 conflict 或失效同样失效 generation。
- 本列 Deck selection/DeckStep，或显式 focus handoff target 改变。
- Mission Control/Exposé 开始或结束、Space 切换、session 从初始化/退出状态变化。

只重置“稳定计时”，不使当前 frame transaction 失效的输入：同 generation 的 write/retry、`ObservedWindowFrame` 的短暂 motion/抖动、focus submission 的进度、以及**其他列**的 focus 改变。其他列 focus 只更新全局 `FocusedActive`，不能重置本列 250 ms（ADR 0023 `:328-329`, `:363-369`）。

`Witness` 的变化必须由一个 reducer 在一次批处理里合并。若当前 transaction 在 `Applying/AwaitingFrame/AwaitingFocus`，先发 `PresentationEvent::ReplaceGeneration(cause)`；下一稳定点再 `begin_target`。如果只是 constraint unknown，按 §1.3 的新 pending-state API 原地停在 Pending，不递增 generation。

## 3. 数据流：从 LayoutStrip 到 native frame 和 focus

### 3.1 输入 snapshot

每帧的 Deck snapshot builder 读取以下 ECS/native 输入，但不修改布局：

1. strip：`Entity + LayoutStrip + NativeSpace + ChildOf(Display) + StripOffset + VisibleNativeSpaceMarker/ActiveWorkspaceMarker`。`NativeSpace.id` 与 `strip.id()` 必须相等；不相等时本 Space 只进入诊断错误，不生成 target。见 `src/ecs/native_space.rs:36-59`, `src/ecs/layout.rs:893-925`。
2. Display：使用 `Display::viewport(dock, config)`，而不是成员 frame 推断；viewport 不可表示时记 Unknown/Unrepresentable（见 `src/ecs/layout.rs:603-681`; `src/manager/display.rs:197`）。
3. column：`LayoutStrip::columns()`、`column_state(index)`、`column_height_items(index)`。Slot x/width来自 `column_positions`，不能从 window frame 反推（`src/ecs/layout.rs:1943-1978`）。
4. participants：按 ADR 0023 的三组独立集合构造，不能用一个 `visible windows` 列表代替（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:384-401`）：
   - layout participants：strip 里的全部 admitted members，保留 authored membership/order；
   - constraint participants：当前 presentation-participating item 的全部 live native members，包含该 item 的非当前 native tab；
   - focus/switch participants：至少有一个 eligible presenting member 的 StackItem；minimized/hidden/unavailable/floating/fullscreen item 不进入该集合。
   现有 `LayoutParticipants` 只回答“是否参与 layout projection”（`src/ecs/params.rs:574-597`），不足以表达另外两组；新增只读 adapter，不能把它的 `contains` 改名后复用成三义谓词。
5. native range：每个 member 的 `NativeWindowSizeRange` 加上当前 `WindowKey`/incarnation/NativeSpace witness；见 §4。
6. focus：`FocusCoordinator::snapshot()` 的 confirmed/requested/untracked；不要直接读 `FocusedMarker`（`src/ecs/params.rs:482-494`）。
7. overview/initialization/exit：`MissionControlActive`、`Initializing`、`ExitInProgress` 只进入 effect gate，不进入 authored state。

### 3.2 纯几何派生

对每个 column：

1. 从原始 intent 得到 requested slot values；保留 f64 的受控点，在进入 AxisFit 前一次 `round` 成 `i64`。不得从 observed frame、animation frame 或 window bounds 反推 authored width/height。
2. 每个 item 的每个 member 分别在 width/height 轴使用该 member 自己的 `padding.horizontal/vertical` 做一次 checked padding 转换；再按 item merge。item width evidence 再按整个 column merge。`AxisFit` 的 helper 已经实现这部分（`src/axis_fit.rs:177-297`）。
3. 构造 `ColumnGeometryInput`：`ColumnViewport` 使用 column 的局部 x/slot width、viewport height、整条 strip 的 viewport width；`items` 保持 stack 顺序；`active_item` 是本列 remembered selection（若无效则 fallback）。然后在唯一入口 `derive_column_geometry` 派生（`src/deck.rs:49-73`, `:155-216`）。
4. 纯结果映射：
   - `ColumnGeometryOutcome::Derived` → 写入只读 snapshot；若 mode 或 summary/active completeness 改变，再成为候选 target。
   - `Pending(NativeEvidenceUnknown)` → `PresentationSettlement::Pending(NativeEvidenceUnknown)`；不产生 frame/focus。
   - `Blocked(ConstraintConflict)` / `Blocked(UnsupportedConstraint)` / `Blocked(Unrepresentable)` → 保留最后 stable native frame，冻结本列新效果。
   - `InvalidInput` → 视为实现不变量错误：`error!` + 诊断，不把它伪装成用户布局冲突，也不提交 frame；保存 last stable，停止本列新效果直到 witness 变化。
5. 纯 geometry 的 frames 是**局部 padded slot rectangles**。发给 WindowApi 前只加 strip 的全局原点：`x = StripOffset.x + rect.x`，`y = StripOffset.y + rect.y`。`WindowApi` 自己通过 `native_frame/native_size` 反向去掉 padding（`src/manager/padding.rs:44-76`; `src/manager/windows.rs:976-1005`），绝不能在这里再减一次。

Deck 模式的 width 仍是普通列槽宽：如果 merged min 大于当前槽，先扩大有效槽并依赖横向 `StripOffset`；只有单列有效宽超过整条 viewport 才是 summary Horizontal Oversized。纵向每个可适配 item 请求完整 viewport；max 形成 Slack；oversized item 从顶部锚定；所有 item 共用 top-left origin（ADR 0023 `:194-203`, `:184-192`）。

### 3.3 选择、target 和写入

1. `ColumnSelection` 由本列 remembered selection、confirmed focus visit、DeckStep 或 fallback 更新；非焦点列的 DeckStep 可以单独走到 Settled，不等待全局 focus（ADR 0023 `:460-464`）。
2. 将纯 snapshot 转成 `PresentationCandidate`。本方案建议 candidate 的 frame `members` 覆盖**该列所有 Deck item 的当前可呈现 surfaces**，而 `focus_target` 只指向 active item 的代表 surface。原因：Deck 要让所有 stack item 共享 viewport origin，不能让 inactive item 留在旧 stack 坐标；native tab 的 inactive member 仍参与 constraint merge，但不作为独立 frame write，只有当前 presenting surface 可写（`src/manager/windows.rs:162-179`, `:1243-1245`）。这一点需要协调者确认，见 §11。
3. 目标进入 `ColumnPresentation::begin_target`；若列只有 selection 变化，仍建立 `PresentationOnly` 新 generation。250 ms quiet 后产生 `ReadyToApply`，`issue_frame_writes` 生成每个 member 的 `FrameWrite`（`src/presentation.rs:1696-1748`）。
4. Deck 专用 executor 只消费 `FrameWrite`，不消费 layout renderer 的普通 target。每个 write 附一个 `DeckWriteTicket`，校验 strip、column、item、`NativeMemberKey`、incarnation、当前 NativeSpace、`is_presenting()`、当前 availability、没有 reassign/fullscreen/visibility 冲突。
5. 写 frame 成功后，只报告 `FrameWriteResult::Applied`；AX 暂时错误报告新的 `Uncertain`；只有 definitive AX refusal 报告 `Refused`。`WindowApi::set_frame` 的返回值不是 stable success evidence；后续 250 ms/1 s/5 s readback 仍必须执行（ADR 0023 `:425-433`, `:437-458`）。
6. 所有 member 的同一 generation readback 都匹配 target 后才能发布 `StablePresentation`。若任一 member identity 不再匹配，旧 ticket/readback 只能是 observation，不能完成新 generation（`src/presentation.rs:1976-2064`, `:2333-2402`）。
7. 当 `stable` 已发布且 `request_focus=true`，才产生 `FocusSubmission`；executor 调用现有 `SpawnCommandsExt::focus_entity(entity, true)` / `FocusWindow`，而不是 `focus_with_raise`。只有 `FocusCoordinator` 的 confirmed focus 精确匹配 item/surface/incarnation 时，pure transaction 才进入 Settled（`src/ecs/focus.rs:684-734`, `:899-989`, `:1044-1189`）。
8. 没有 focus handoff 时 frame 稳定即可 Settled；保持全局 focus 不变。显式 handoff failure 保持最后 stable native frame 和 `FocusCoordinator` 的 confirmed focus，不写猜测 frame、不调用 adoption/alignment。

### 3.4 与普通 frame pipeline 的互斥

这是落地时最容易出错的一条。

- `DesiredWindowFrame` 继续表示**authored layout 目标**（`src/ecs/window_frame.rs:17-23`; `docs/ARCHITECTURE.md:91-103`）。
- Deck transaction 不修改 `DesiredWindowFrame`；它把 `FrameWrite.target` 写成 `PresentedWindowFrame` 的 Deck effect 目标，并安装 `DeckWindowLease`/`DeckWriteTicket`。
- 普通 `present_window_frames`、`commit_window_frame`、`window_geometry::observe_external_window_geometry` 对带 `DeckWindowLease` 的 window skip。普通 Render 仍可更新 `DesiredWindowFrame`/`Position`，以便退出 Deck 后立即回到 authored layout；但不得用 spring 覆盖 Deck `PresentedWindowFrame`。
- Deck executor 是唯一同时调用 `WindowApi::set_frame/update_frame` 的 Deck 路径。普通 `commit_window_frame` 仍是 authored path 的唯一 writer。
- 退出 Deck 时移除 lease，令所属 strip/window 重新参与既有 Render/ensure-visible；在移除前按 §7 决定 Stack offset。

这样保持 ARCHITECTURE 的“normal commit 只消费 Presented”不变量（`docs/ARCHITECTURE.md:749-750`），同时不把 `PresentedWindowFrame` 的多个生产者混在同一个 window 上。

## 4. Native 约束采集与 AxisFit 映射

### 4.1 证据形状与生命周期

新增或重构一个内部 witness（建议扩展 `NativeWindowSizeRange` 或添加紧邻组件）：

```text
NativeSizeEvidence {
  member: NativeMemberKey { window: WinID, incarnation: WindowIncarnation, native_space: WorkspaceId },
  state: Unknown | KnownUnbounded | Known { min, max },
  observed_at: Duration,
}
```

规则：

- `KnownUnbounded` 必须是平台明确声明，独立于 `Unknown`；`i32::MAX` 的 unbounded sentinel 也必须在适配时变成 `KnownUnbounded`，不能作为有限 max 传给 AxisFit。
- 同一 incarnation/NativeSpace 的偶发 missing、`Unusable` 或读取错误可以保留上一次 accepted state 并继续重试；从未得到可信值的轴保持 Unknown。当前 range refresh 已对 missing/unusable 保留旧值（`src/ecs/layout.rs:354-368`），可复用该生命周期。
- `WindowIncarnation` 改变、surface handover 完成、NativeSpace 不再是该 strip、`WindowUnavailable` 确认移除、Space reassignment pending 或 fullscreen 离开 strip 时，证据立即 invalid → Unknown。不能把旧 range 跨表面带入新 target。
- 迟到的旧 incarnation readback 只保留在诊断；不参与 merge，不完成 transaction。
- 约束变化（Unknown→Known、Known 值改变、Conflict 出现/消失）使对应列 generation 失效并重新计 250 ms；只读到同一个值不重置。

### 4.2 Axis 映射

对每个 member：

1. 如果是 `Unknown/Unusable` 或 witness 不是当前 window/incarnation/space → `NativeAxisObservation::Unknown`。
2. 如果是 unbounded → `KnownUnbounded`。
3. 如果是 known `min,max`：
   - 该轴 max 是平台 unbounded sentinel → `KnownUnbounded`；
   - 否则 `bounded_from_points(min,max)`；非 finite/越界 → `Unusable`，最终映射 Unknown，不当作 unbounded。
4. 用该 member 自己的 padding 调用 `convert_native_axis_observation`；负 padding 或 checked overflow → `Unrepresentable`。
5. 同一 StackItem 的所有 constraint members 调 `merge_axis_evidence`：任一 Unknown/Unusable => Unknown；所有 unbounded => KnownUnbounded；有 bounded 则 `min=max(mins,1)`, `max=min(maxes)`；不饱和。
6. 再把该列所有 item 的 width evidence merge 成 `ColumnGeometryInput.column_width_evidence`；item height evidence 留在 `DeckItemInput.vertical_evidence`。

注意现有 `sync_stack_height_constraints` 的 `saturating_add` 和 `None` 语义（`src/ecs/layout.rs:431-489`; `src/ecs/height_intent.rs:149-162`）只能继续服务当前 Stack/authored path，不能被 Deck 约束采纳器复用。

### 4.3 失败分类

| 输入事实 | 映射 |
| --- | --- |
| 当前 surface/incarnation/NativeSpace 没有可信值、或 range malformed/unusable 且无 prior | `Pending(NativeEvidenceUnknown)`；保留 generation（需新增不推进 generation 的 pending API） |
| bounded interval `min > max` | `Blocked(ConstraintConflict)` |
| padding/负值/checked arithmetic/final i32 conversion 失败 | `Blocked(Unrepresentable)` |
| 原有 API 明确标为 unsupported/coupled，无法表达为独立区间 | `Blocked(UnsupportedConstraint)` |
| 无 eligible focus/switch target | transaction `Failed(TargetUnavailable)`，settlement 仍 Pending，不清 stable/confirmed focus |
| geometry input 结构错误（空 items、重复 item、active 不在 items） | 内部 invariant error：不新写 frame，保留 last stable，等待 witness 变化；不伪装为 Conflict/Oversized |
| write 暂时无 readback 或 motion | `Pending(FrameInFlight)`，同 generation readback/retry |
| final stable mismatch / definitive refusal / budget exhausted | `Blocked(PresentationUnconfirmed|PresentationRefused)`；`PresentationOnly` 不 alignment/adoption |

几何比较只用 slot rect；native readback 继续使用现有 ±1 点等价（`src/presentation.rs:117-126`）。不得用 frame 相近、AX anchor 相近、同尺寸或相邻坐标建立窗口/tab identity；连续性只来自 ADR 0013 的 Space handover（`docs/adr/0013-space-handover-only-native-identity.md:5-36`）。

## 5. 输入接入

### 5.1 wheel：一个 reader，按列模式分流

`scroll_strip` 已经是同一 frame 内唯一读取 `InputEvent::Scroll/Swipe/TouchpadDown` 的系统（`src/ecs/scroll.rs:305-341`, `:472-623`）。不要新增第二个 `MessageReader` 来消费同一批垂直 delta。将现有函数改成 `DeckInputRouter`：

1. 保留 `read_gesture_input`、`swipe_sensitivity` 和 `SwipeGestureDirection` 作为唯一归一化来源；得到每帧聚合的 horizontal/vertical delta。
2. 用现有 `find_window_at_point -> strip.index_of` 找到命中列；若命中不到窗口但 `FocusCoordinator` 有该 strip 的 focused active，可用该列作为有明确归属的 fallback。不能用几何最近邻猜身份。
3. 查 `DeckPresentationSet` 的 committed/raw mode：
   - Stack：继续现有 `scroll_column_under_cursor`，写 `ColumnState.scroll_offset_y`；
   - Deck-Fill/Deck-Oversized：把 `vertical_delta` 作为 `RawVerticalInput::ScrollDelta` 喂给**该 ColumnId 自己的** `VerticalInputNormalizer`，最多产生一个 `StepDirection`。消费垂直 delta，不写 `scroll_offset_y`，水平 delta 继续走既有 `StripOffset`。
4. 默认归一化阈值使用 `VerticalInputConfig::new(1.0, direction)`，因为现有 scroll normalizer 的测试基线就是 1.0（`src/deck_input.rs:802-835`）；方向和 `swipe_gesture_direction` 一致。阈值需要在真机校准，但不能让 delta 大小一次跳过多个 item。
5. normalizer 生命周期绑定 `(strip, ColumnId, committed mode)`：进入/离开 Deck、列重建、display reconnect、overview 开始、transaction Blocked 时清空；方向反转由 normalizer 自身清空 remainder。不能用一个全局 accumulator，否则一列的剩余量会驱动另一列。
6. 当前列 transaction 不是 Selecting/Settled 时，DeckStep 被消费但不排队；`Blocked` 只允许显式 retry/新 generation，不能让 timer 自动重放（ADR 0023 `:410-413`, `:456-458`）。

### 5.2 hotzone

`hotzone_click_trigger`（`src/ecs/mouse.rs:69-125`）保持水平导航和 Stack 垂直导航，仅在命中的 focused-active 列处于 Deck 时替换 Top/Bottom：

- Top → `RawVerticalInput::Hotzone(Top)`，Bottom → `Bottom`；
- Left/Right 继续原 `left_neighbour/right_neighbour`；
- 每个 click 最多一个 step；首尾 clamp，不 wrap（ADR 0023 `:408-410`）；
- 不把 pointer entry 当 click：当前输入只有 `HotzoneClick`（`src/events.rs:273-274`, `src/platform/input.rs:332-345`），首版不承诺 “enter 自动重复”。

### 5.3 focus handoff 默认规则

采用 ADR 0023 的显式规则（`:415-423`）：

- 当前 focused-active 列内的 wheel DeckStep：`request_focus = true`；
- 背景列（没有该 strip 的 confirmed focus）的 wheel DeckStep：`request_focus = false`，只发布该列自己的 active presentation；
- Top/Bottom hotzone 的 click/显式激活：`request_focus = true`；
- 背景列中一个已经 `Pending(FocusInFlight)` 的列不阻塞另一列 frame transaction；
- 任何 focus handoff 只能走现有 `FocusCoordinator`，不得用 `FocusedMarker` 或 `active_requested` 伪造 confirmed focus。

## 6. 效果顺序、authority 和失败保持

### 6.1 真实顺序

```text
input / confirmed focus / layout+constraint change
  -> 新 witness（必要时 invalidate generation）
  -> Selecting + 250 ms quiet
  -> Applying (PresentationOnly)
  -> frame write per presentable member
  -> same-generation readback at 250 ms / 1 s / 5 s
  -> all member frames stable
       | request_focus=false -> Settled (global focus unchanged)
       | request_focus=true  -> exactly one existing FocusWindow submission
  -> confirmed focus matches item/surface/incarnation -> Settled + FocusedActive
```

Mission Control 的权威闸门放在 **Deck transaction scheduler**：overview 开始时当前 Deck generation 记为 `Failed(Deferred)`，已发出的 native call 只观察、不 retry；结束/恢复后新建 generation 并重新等 250 ms。不能依赖普通 `commit_window_frames` 的 `postponed` 分支，因为该分支仍允许普通 write（`src/ecs/systems.rs:1215-1219`），而 ADR 0023 要求 Deck 在 overview 中不开始新的 frame/raise/focus。

关键点：

- 250 ms settle 前只能更新 pure selection/geometry candidate；不能发出 frame、raise、focus 或 alter `LayoutStrip`。
- frame 稳定之前绝不 raise/focus；不能先 raise 旧 active 再写目标 frame（ADR 0023 `:425-433`）。
- `WindowApi::focus_with_raise` 内部先 set front process/key 再 `AXRaise`（`src/manager/windows.rs:1495-1507`）；它不是“focus 成功”的证据，不能把其返回值当作 confirmed focus。
- focus 阶段的 5 s 从 `FocusCoordinator` 实际 submission ack 起算，不是从 Deck 选择起算。提交前被 Mission Control/不可见/application 不可用阻塞时，Deck 保持 `AwaitingFocus` unsubmitted，不能消耗 submission 预算（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:437-458`; `src/ecs/focus/activation.rs:86-135`）。

### 6.2 authority 传播

- 每个 Deck `FrameWrite` 的 authority 固定为 `IntentAuthority::PresentationOnly { presentation_generation }`；retry/readback 只能 `FrameWrite::retry` 继承同一 authority（`src/presentation.rs:1204-1242`）。
- Deck executor 的 API 不接收 `AuthorizedEdit`/field binding，也不调用 `sync.bind_frame_intent`、`RealizationAlignments.record`、`LayoutStrip::set_width_intent`、`set_height_policy`、`set_height_weight_for_alignment` 或 external adoption。
- 新增 `DeckWindowLease` 使普通 `window_geometry::observe_external_window_geometry` 跳过 Deck readback 的 echo；否则一个 Deck frame 可能被当作外部 gesture/adoption。退出 Deck 后才恢复普通 observation ingress。
- 最终 mismatch 即使显示了一个稳定 frame，也只能进入 `FinalMismatch` 诊断并 `Blocked(PresentationUnconfirmed)`；如果 authority 不是 authored，`IntentAuthority` 类型上没有 alignment gate，runtime 也必须没有 fallback 分支。
- 首次实现测试必须覆盖“Deck write 失败后 authored intent revision/weight 不变，`RealizationAlignments` 无新记录，`adopt_*` 未被调用”。

### 6.3 readback 与 retry

- Deck executor 使用完整 `set_frame(target)`，因为它要把所有 member 放到同一个 padded frame；不能复用 `write_window_frame` 的“只 move/height-only”优化来把多个点击写成不同目标。`set_frame` 的返回 frame 只作为本次 native call 的 readback/diagnostic，不单独证明稳定。
- 每次 write 后建立 `DeckWriteTicket { generation, member, write_generation, target, next_probe }`。按 `PresentationBudget::frame_readback_offsets`（250 ms、1 s、5 s）调用 `WindowApi::update_frame`，把 identity 转换回 `FrameObservation` 喂给同一 `ColumnPresentation::handle`；不可提前消费，不可在晚到的旧 generation 上完成新 transaction。
- AX 暂时错误：报告 `Uncertain`。状态机必须把 `Uncertain` 视为“本次 native 调用未确认、但允许后续 readback”，而不是 frame success；definitive AX refusal 才报告 `Refused` 并进入 `PresentationRefused`。没有可信 sample 时保持 `AwaitingFrame`，由 state machine 的 bounded retry 决定下一 attempt。
- 多成员 item 只重试尚未 stable 的 member；任一 member 的 identity changed、NativeSpace changed 或 incarnation changed → 旧 ticket 无效，整个列进入新 generation/Pending 或 Blocked，不使用旧读回“补齐”。
- 失败时 `StableNativePresentation` 和 `FocusCoordinator.confirmed_entity()` 都必须保留；不要为了回到 Stack 写一帧猜测的 layout target。只有用户显式 retry/新证据生成新 generation，或关闭 Deck 效果并把 lease 移除，才允许普通 pipeline 再次接管。

## 7. 观测、诊断和 Bar

### 7.1 第一阶段诊断字段

`spool space layout inspect --source spool --show presentation`（名称可落在 `Resource::SpaceLayout` 的 valid path）至少输出：

- Space：`space_id`, `display_id`, `visible`, `active`, `viewport`, `topology_generation`, `runtime_mode`, `effect_eligibility`。
- Column：`column_id`, ordinal/kind, `layout_participants`, `constraint_participants`, `focus_switch_participants`, `mode_raw`, `mode_committed`, `mode_hysteresis`, `summary`, `active`, `selection`, `selection_reason`, `focused_active`。
- Transaction：`generation`, `settlement`, `reason`, `transaction`, `quiet_since_ms`, `write_attempts`, `next_probe`, `last_stable_native`, `blocked_since_ms`, `authority`（始终 `presentation_only`）。
- Evidence：每个 member 的 `window_id`, `incarnation`, `native_space`, `surface_presenting`, `range`（unknown/known_unbounded/known/min/max）, `padding`, `padded_evidence`, `merge_source`;
- Projection：`axis_fit` 每一步的 `available/requested/effective/fit`，`projection_chain`, `requested_height`, `stack_content_height`, `effective_column_width`, `oversized_axes`。
- Failure：`unknown`/`conflict`/`unrepresentable`/`invalid_snapshot`、last stable frame、last confirmed focus、以及“未执行 native effect”的原因。

建议在 `src/inspection/spool.rs:209-227` 的 layout row 中增加 `presentation` 子对象，在 `crates/shared_types/src/inspection.rs:452` 和 :456-507 增加该 selection path。`session` 的 Spool source 可加 `presentation` 摘要，但 Native source不得伪造对应数据（现有 focus 路径的边界是同样原则，`src/inspection/spool.rs:339-404`）。

### 7.2 tracing

使用专用 target `spool::deck`，只在状态变化/attempt 产生记录，避免每帧刷屏：

- `deck_snapshot_change`：space/column/generation, mode, selection, participant counts, evidence outcome；
- `deck_generation_invalidated`：cause、old/new generation、witness diff；
- `deck_effect_gate`：ready/deferred, overview/visibility/ownership/initializing reason；
- `deck_frame_write`：generation/member/write attempt/target/result/elapsed；
- `deck_frame_readback`：probe offset、target/observed、identity match、result；
- `deck_focus_submit` / `deck_focus_readback`：existing FocusCoordinator version、outcome、surface/incarnation；
- `deck_blocked`：reason、last stable frame、last confirmed focus、whether any later retry is allowed。

复杂 snapshot/reconcile systems加 `#[instrument(level = Level::DEBUG, skip_all, fields(space_id, display_id, column_id, generation))]`；不要把 full frame 或 pointer 坐标在高频 INFO 里打印。

### 7.3 Bar

第一阶段不改变真实窗口行为时，Bar 只增加**诊断标记**：

- `BarColumn` 增加 `presentation: Option<BarDeckStatus>`，字段为 raw/committed mode、active completeness、settlement、focused-active；由 `BarStateParams::project_windows` 从 `DeckPresentationSet` 查询。
- `DeckRuntimeMode::Diagnostic` 时在 column 图标后用 `D`（Deck settled）、`D*`（pending）或 `!`（blocked）表示；`Off` 不画任何新增标记，现有布局/封装/菜单带不变。
- `DeckRuntimeMode::Enabled` 是否长期显示标记，建议默认只在 diagnostic/开发构建显示；生产是否保留由协调者决定（见 §11）。Bar 不读取 Deck 的 write ticket，也不触发 focus。

## 8. 分阶段实施 slices

所有阶段均保留 `DeckRuntimeMode` 的三态开关；默认 `Off`，`Diagnostic` 可只读计算，只有 `Enabled` 允许 native effect。阶段之间不得合并成一次大提交。

### Slice A：ECS snapshot、只读 geometry 与诊断

**目的：** 证明现有纯切片能在真实 ECS snapshot 上稳定派生，但不改变任何布局或 native 行为。

**可修改文件：**

- 新增 `src/ecs/deck_runtime.rs`（snapshot builder、participant adapter、witness、`DeckPresentationSet`、diagnostic reducer）。
- `src/ecs.rs`（模块/plugin、调度顺序、`DeckRuntimeMode` resource）。
- `src/presentation.rs`（仅修 ID 域和新增保留 generation 的 pending API；若本 slice 不做状态机可先只加 snapshot 类型）。
- `src/inspection/spool.rs`、`crates/shared_types/src/inspection.rs`（只读 `presentation` selection）。
- `src/bar/model.rs`、`src/bar/state.rs`、`src/bar/runtime.rs`（诊断字段/标记；必要时 `appkit.rs` 渲染小标记）。
- `src/tests/deck_runtime.rs`、`src/tests.rs`（注册测试模块）；必要时 `src/tests/mocks.rs`。

**checklist：**

- [ ] 每个 strip 只创建一个 `DeckPresentationSet`；Space/Display detach/reconnect 后状态不复制到另一个 strip。
- [ ] `ColumnId`、`StackItemId`、`WindowKey`、`WindowIncarnation`、`NativeSpace` 在 snapshot 中有完整 provenance；无 u64→u32 截断。
- [ ] 三组 participant 分开生成；native tab 的 inactive member只进 constraint set。
- [ ] 每个 member 的 padding 只加一次；Unknown/Conflict/Unrepresentable 分别可见。
- [ ] `DeckRuntimeMode::Off/Diagnostic` 下 MockWindowApi 的 set_frame/reposition/resize/focus/raise 计数全为 0，`DesiredWindowFrame`、`PresentedWindowFrame`、`StripOffset`、`FocusedMarker` 均不因诊断变化。
- [ ] `spool space layout inspect --source spool --show presentation --json` 能区分 raw 与 committed mode、Pending/Blocked、selection/focused-active。
- [ ] Bar 在 Off 下逐像素/快照不变；Diagnostic 只多标记。

**测试矩阵：**

- 两列同 Space、两 Display/Space 同 ColumnId 不串状态；
- 正常 Stack / Deck-Fill / Deck-Oversized / Slack / Horizontal Oversized；
- 多成员同 item：一个 Unknown 使 item Unknown；两个 bounded merge 为 max(min)/min(max)；一个 unbounded + 一个 bounded 取 bounded；已知 min>max 为 Conflict；
- unknown range bootstrap、known→unusable 保留 prior、incarnation change 使 prior 失效、late old observation 被丢弃；
- minimized/hidden/fullscreen/floating/unavailable/ordered-out 的 participant membership；
- diagnostic system repeated frames 不重复推进 generation、不写布局。

**回滚/开关：** `DeckRuntimeMode::Off` 仍保留模块但不运行 snapshot，或 `Diagnostic` 只读；删除/禁用 plugin 不改变现有行为。

**验收证据：** Mock write counters 为 0；`cargo test -p spool -- deck_runtime::`、inspect JSON 样例、Off/Diagnostic Bar 截图和日志。

### Slice B：Deck input integration（无 native raise）

**目的：** 将 wheel/hotzone 分流到 per-column selection state，验证 Stack 行为不变，但不产生 frame/focus/raise。

**可修改文件：**

- `src/ecs/deck_runtime.rs`（selection reducer、normalizer ownership、focus request bit）。
- `src/ecs/scroll.rs`（单一 reader 分流；只在 Deck 消费垂直 delta，Stack 保持原路径）。
- `src/ecs/mouse.rs`（Top/Bottom hotzone 的 Deck 分支；Left/Right/Stack 原路径）。
- `src/ecs.rs`（system order / marker）。
- `src/config.rs`（若 `DeckRuntimeMode` 需要从配置构造；只增加 mode，不暴露内部阈值）。
- `src/deck_input.rs` 仅在有明确单一阈值 API 需要时修改；不要在 runtime 复制 normalizer。
- `src/ecs/scroll.rs`、`src/ecs/mouse.rs` 的 inline tests；`src/tests/interaction.rs`；`src/tests/deck_runtime.rs`。

**checklist：**

- [ ] Stack 模式 wheel 仍只写 per-column `scroll_offset_y`，方向/惯性/尺寸行为不变。
- [ ] Deck 模式 wheel 最多一步、不按 magnitude skip item、反向清 remainder、水平轴不受影响。
- [ ] 无 hit/untracked/untracked overview/floating/fullscreen 时，Deck 不猜列；不调用隐含 focus。
- [ ] 当前 focused-active 列 wheel 生成 `request_focus=true`；背景列 wheel 仅本地 active；explicit hotzone 为 true。
- [ ] transaction active/Blocked 时输入被丢弃/拒绝，不排队；其他列仍可 Settled。
- [ ] 本阶段任何路径都不调用 `FocusWindow`、`set_frame`、`reposition`、`resize`，Mock 计数为 0。
- [ ] 进入 Deck 不写 Stack offset；退出时状态尚未接 native也要保留 selection memory。

**测试矩阵：**

- 一 notch 一步；一次大 delta 仍一步；阈值 remainder；方向反转；NaN/inf discarded；
- 两个 Deck 列各自 normalizer 不串；切回 Stack 后 normalizer 清空且 offset writer 恢复；
- Top/Bottom click 在 Deck/Stack 分别走不同路径；Left/Right 不变；
- 非 focused 列 Step 不抢 focus，focused-active Step 只请求一次 handoff；
- Mission Control active 下 scroll/hotzone 不更新 Deck target；
- 现有 `src/ecs/scroll.rs`/`src/ecs/mouse.rs` 回归测试全绿。

**回滚/开关：** 同一个 mode：`Off` 不安装 input router 的 Deck 分支；`Diagnostic` 可记录计划但仍不产生 native effect；失败可恢复原 `scroll_strip`/`hotzone_click_trigger`。

**验收证据：** system tests 的 request traces、Stack offset before/after、Deck step logs、Mock focus/write counters 为 0。

### Slice C：Deck frame write/readback（无 raise）

**目的：** 让 Deck geometry 通过 PresentationOnly transaction 真实写入和读回，不进行 focus handoff，不触碰 authored alignment/adoption。

**可修改文件：**

- `src/ecs/deck_runtime.rs`（Deck executor、`DeckWindowLease`、`DeckWriteTicket`、readback timer）。
- `src/presentation.rs`（`FrameWriteResult::Uncertain`/等价语义；若需要，新增 due-readback 的 typed ingress）。
- `src/ecs/window_frame.rs`（如果 lease/ticket 需要与 Present/Desired 的 schema 同处；保持普通路径 API 不变）。
- `src/ecs/systems.rs`、`src/ecs/present.rs`（对 `DeckWindowLease` 的 skip/filter；普通 authored path 不改）。
- `src/ecs/window_geometry.rs`（Deck-controlled echo 不进入 external settlement/adoption）。
- `src/ecs.rs`（Deck executor 的 PostUpdate/Update ordering）。
- `src/ecs/layout.rs`（只在需要暴露 raw requested width/height adapter 时添加只读 helper；不得替换现有 realization）。
- `src/tests/deck_runtime.rs`、`src/tests/window_frame_architecture.rs`、`src/tests/native_range_bootstrap.rs`、`src/tests/column_intent.rs`、`src/tests/height_intent.rs`。

**checklist：**

- [ ] 只有 `Enabled` + Ready + visible/owned/current-surface 才调用 set_frame；Off/Diagnostic 全为 0 次。
- [ ] 所有 frame target 携带 `PresentationOnly`；普通 `sync.bind_frame_intent` 仅对非 Deck window 调用。
- [ ] 每个 member 只用当前 `WindowKey+incarnation+NativeSpace`；handover/incarnation 变化使 ticket stale。
- [ ] readback 在 250 ms/1 s/5 s checkpoint 才被接受；早到 sample 不作为稳定。
- [ ] 多成员部分成功只 retry 未稳定 member；单成员失败不发布部分 stable。
- [ ] 最终失败时 authored `WidthIntent`/weight/policy 和 `RealizationAlignments` 不变；最后 stable native frame/confirmed focus保留。
- [ ] 退出 Deck/关闭 mode 后，普通 Render/commit 能重新取得目标；旧 Deck ticket 不写新 generation。
- [ ] 普通 Stack 布局、非 Deck window、floating/fullscreen/transfer 不回归。

**测试矩阵：**

- 单/多 member 全部 Applied 且三次 readback；250 ms 前 early sample 拒绝；1 s/5 s final mismatch；
- AX transient -> Uncertain -> later match；definitive refusal；timeout -> 3 attempts -> Blocked(PresentationUnconfirmed)；
- late readback after new generation -> observation only；旧 incarnation 同 WinID 拒绝；
- 一个 item oversized/另一个 Fill，member max Slack；横向 oversize + 纵向 Deck 独立；
- 多 Display 中一个 strip 写失败且另一个 strip Settled；
- `PresentationOnly` final mismatch 无 alignment/adoption；authored control case 仍走原 alignment；
- existing `cargo test -p spool -- window_frame::`、`native_range_bootstrap::`、`column_intent::`、`height_intent::`。

**回滚/开关：** `Enabled` 是唯一开启 write 的 mode；把模式置回 `Diagnostic` 并移除 lease，保留最后 observed frame，普通 authored pipeline 下一帧重新接管。不得通过写回退 geometry 来“修复”失败。

**验收证据：** Mock request order/attempt/readback logs、`ObservedWindowFrame` 时间序列、authored revision/alignment diff 为零、Stack regression tests。

### Slice D：raise/focus transaction

**目的：** 仅在 frame stable 后，复用现有 FocusCoordinator 完成一次可选 raise/focus；失败不伪造 active/global focus。

**可修改文件：**

- `src/ecs/deck_runtime.rs`（FocusSubmission -> FocusWindow bridge、ack/outcome reducer）。
- `src/ecs/focus.rs`（crate-private typed `FocusActivationSnapshot`/accessor；只暴露，不改变既有行为）。
- `src/ecs/focus/activation.rs`（若需要把既有 250 ms/1 s/5 s probes映射为 typed readback event）。
- `src/ecs.rs`（focus trigger/system order）。
- `src/ecs/focus/stacking.rs`（只在确认 Deck 不应参与某个现有 z-order 分支时加显式 gate；不要复制 stacking policy）。
- `src/tests/deck_runtime.rs`、`src/tests/native_focus.rs`、`src/tests/focus_read_path.rs`。

**checklist：**

- [ ] `request_focus=false` 永不触发 FocusCoordinator；全局 focus 保持不变。
- [ ] `request_focus=true` 只有在所有 member stable 后才触发一次；没有第二个 AXRaise/focus retry。
- [ ] 提交前 visibility/application/Space 不可用时保持 AwaitingFocus unsubmitted；Mission Control 也不消耗 submission deadline。
- [ ] 只有 matching confirmed `WindowKey+incarnation+item` 完成 transaction；`active_requested`/AXRaise 返回值不伪造。
- [ ] 250 ms 内单次冲突不判失败；稳定竞争、definitive refusal、5 s exhausted 进入 Blocked(PresentationUnconfirmed/Refused)。
- [ ] 5 s 后 late matching focus 只作为新的普通 observation；可无重写收束，不能自动重放旧 write。
- [ ] failure 保留 confirmed focus 与 stable native frame；不切回旧 active、不改 authored intent、不 adoption。

**测试矩阵：**

- focused-active wheel/hotzone -> one focus submission；background wheel -> zero；
- frame pending时没有 focus request；frame failure时没有 raise；
- focus coordinator blocked -> no ack/no timeout consumption；overview -> deferred；confirmed other -> stable conflict；exhausted -> Deck blocked；
- same surface/incarnation match；wrong tab/surface/incarnation no completion；handover only via Space leave/join；
- another column Settled while this awaits focus；late match after timeout；machine explicit retry only.

**回滚/开关：** `DeckRuntimeMode::Diagnostic` 保留 selection/frame computation 但不发 FocusSubmission；可由配置立即停用；已有 FocusCoordinator 请求不被 Deck 取消，除非它的 input owner被明确取消/替换。

**验收证据：** focus request trace、activation diagnostics、no duplicate AXRaise、confirmed focus timeline、authored intent unchanged。

### Slice E：真机验收与默认启用

**目的：** 在有真实窗口、透明窗口、Mission Control、z-order 和多 Display 的条件下验证；在此之前保持默认 `Off`。

**可修改文件：**

- `src/config.rs`、`docs/CONFIGURATION.md`（mode 默认值/开关说明）。
- `src/tests/` 的回归测试和 `docs/reviews/evidence/deck-runtime/` 的验收记录。
- 只在证据通过后，才修改默认 mode 为 On；不把内部阈值暴露成用户可调项。

**真机 checklist：**

- [ ] 256 个以上单 item/多 item/混合栈场景中，Stack 模式与当前 HEAD 行为一致；只有稳定溢出进入 Deck。
- [ ] 透明、半透明、无标题栏、sheet/drawer、app modal 的可见性、点击与 key window 行为。
- [ ] Mission Control/Exposé/Show Desktop 开始/结束：不丢 desired state、不借用旧 readback、结束后 250 ms 重建。
- [ ] AX 可访问性树、VoiceOver、应用切换器、窗口列表仍可观察到 inactive 窗口；记录为限制而非 bug 掩盖。
- [ ] 同应用 native tabs：切换 tab 不创建 StackItem、不按矩形/AX anchor 合并表面，handover只由 Space leave/join 接续。
- [ ] 多 Display + 多 Space，同步输入/滚轮；每个 display 的 strip 独立，不共享 presentation/normalizer/generation。
- [ ] user-minimized/hidden/fullscreen/floating/order-out；不自动 unminimize/order-in；fullscreen 离开 strip，退出后走普通 admission。
- [ ] z-order、AXRaise、hit-test、transparent background、max Slack/oversized edge slop。
- [ ] app 拒绝完全相同 frame、动画中 readback、长期无响应；每次都停在 stable native/confirmed focus，有可读诊断。

**验收证据：**

- 每个场景的原生窗口/space/tab 输入、`spool space layout inspect --source spool --show presentation --json`、`spool session inspect --source spool --show focus --json`、`RUST_LOG=info,spool::deck=debug,spool::focus_diagnostics=debug`；
- 前后 frame/轨迹、点击命中、AX/cg 观察、失败时的 Blocked 证据；
- 任何写入只来自 Deck executor 或 authored executor，不能从日志中出现“diagnostic mode + set_frame”。

**回滚/开关：** 保持 `DeckRuntimeMode::Off` 可即时关闭；配置解析失败或版本不支持必须 fail closed 到 Off/Diagnostic，不能猜测启用。默认启用改动单独提交并可 revert。

## 9. 与现有实现的冲突与保留/替换决策

| 冲突点 | 当前实现 | 决策 |
| --- | --- | --- |
| ADR 0022 column scroll | `scroll_strip` 直接写 `ColumnState.scroll_offset_y`，focus 可继承（`src/ecs/scroll.rs:343-457`, `:512-623`） | **保留 Stack 路径**；只在 Deck-Fill/Deck-Oversized 分流到 Deck input。`ColumnState.scroll_offset_y` 不删除，Deck 不写它。退出 Deck 后按新 content/viewport 重新 clamp，不保留 Deck 的“无滚动”。 |
| ADR 0017 strip offset | `StripOffset` 是全局 strip offset，普通 render 读取它（`src/position.rs:67-117`, `src/ecs/render.rs:179-219`） | **完全保留**。Deck 只移动纵向 presentation，不影响水平 strip offset/position mode。 |
| existing hotzone/focus | Top/Bottom 是 `vertical_neighbour` + explicit focus（`src/ecs/mouse.rs:105-123`） | Stack 保留；Deck 替换为 DeckStep。Left/Right 保持列导航。不能因 Deck mode 改变全局 focus policy。 |
| `DesiredWindowFrame` realization | 普通 pipeline 以 Render→Diff→Present→Commit 写 authored target（`src/ecs/window_frame.rs:17-35`, `src/ecs/systems.rs:1379-1592`） | **普通 authored/Stack/floating/default path 不变**。Deck 作为 `PresentedWindowFrame` 的 effect-only projection + lease，被普通 Present/Commit skip；不把 Deck 当 authored target，不写入 layout intent。 |
| LayoutStrip mutation-only visible state | 现有 authored edits/commit有 visible/owned 临时限制（`docs/ARCHITECTURE.md:80-111`; `src/ecs/systems.rs:1381-1407`） | **不在 Deck 中扩大写权限**。Deck state 可在不可见 Space 计算/保留，但首版 effect gate 只在当前可见/唯一归属 Space 执行；不可见状态不触发 focus/Space 切换。 |
| ADR 0006 declarative separation | 当前 realized frame 会通过 `WindowStateSync` 进入 alignment，Mission Control 仍可 postponement（`src/ecs/reconcile.rs:74-95`, `src/ecs/systems.rs:1215-1219`） | Deck 自己的“accepted state”与 native 完成分开：Pending/Blocked 是诊断，可保留 desired selection；Deck write 失败不能改 authored state。普通 authored path 的 ADR 0011 规则不替换，只在 Deck lease 上显式排除。 |
| existing focus outcome | FocusCoordinator 已有 250 ms/1 s/5 s 和 one-submission（`src/ecs/focus.rs:1044-1189`; `src/ecs/focus/activation.rs:9-135`） | **复用单一 coordinator**；Deck 只加 typed ack/readback，不新造第二套 native focus retry。 |

### 9.1 不得进入旧路径的入口

- `LayoutStrip::set_width_intent`, `set_height_policy`, `set_height_weight`, `set_scroll_offset_y`、Stack/Unstack/Space membership writers：Deck 完全禁止。
- `sync.bind_frame_intent`, `WindowStateSync` alignment、`WindowGeometrySettling` adoption：仅普通 authored/native gesture 路径。
- `FocusCoordinator.requested_entity` 不能作为 confirmed focus；Bar 的“live focus”只用于显示，不完成 Deck transaction。
- `LayoutStrip::representative`/`vertical_neighbour` 不能用来建立 native identity；它们只选 StackItem/representative。
- `WindowManager` 的 AX chrome anchor只能作为 write/raise safe guard，不能选 tab/identity（ADR 0013 `:21-23`）。

## 10. 风险、真机门槛与首版不承诺事项

| 风险 | 处理 | 首版边界/需测试 |
| --- | --- | --- |
| 透明/半透明窗口 | 普通 geometry + raise，不伪造隐藏/order-out | 必须真机；不能承诺视觉上只剩 active item。 |
| Mission Control / Exposé | `MissionControlActive` effect gate、开始即 defer/invalidate、结束新 generation + 250 ms | 必须真机；不依赖旧 readback，不在 overview 开始/期间切换 mode。 |
| AX 可见性/辅助功能 | active 只是 Spool presentation；不假设系统隐藏 inactive | 必须真机；inactive 可能仍在 AX、app switcher、VoiceOver。 |
| z-order / hit-test | 只在 frame stable 后一次 raise/focus；不把 AXRaise 当成功证据 | 必须真机；透明/oversized 背景可能可点，需记录限制。 |
| native tabs / handover | 一个 StackItem；constraint 包含 inactive tab，frame只写当前 presenting；只有 Space handover 建立 continuity | 必须真机；不能用 AX anchor/矩形匹配补身份。 |
| 多显示器/多 Space | 状态按 strip/WorkspaceId/Display 分离；detach 保留但不跨 display 复制 | 必须真机；每个 Display 独立验收。 |
| user-minimized / hidden / ordered-out | 不进 focus/switch；不自动 unminimize/order-in；layout membership 保留 | 必须真机；恢复时重新读 constraint/incarnation。 |
| native fullscreen | 现有 `NativeFullscreen` window fact；离开 strip，平台拥有 frame（ADR 0016） | 必须真机；退出走普通 admission，不混入 Deck。 |
| max Slack / oversized | AxisFit 分类，不把 Slack/Conflict 当 Oversized；oversized 顶部锚定，不造负坐标 sliver | 必须真机；当前测试环境只证明特定负坐标限制，不能外推所有 macOS。 |
| app 拒绝同尺寸/动画 readback | bounded readback + stable mismatch；不反写 authored intent | 必须真机；只能标 realization failure。 |
| generation/authority 误用 | typed `PresentationOnly` + lease + tests | 代码审查和 Mock 测试；不能只依赖调用顺序。 |
| 旧残影/z-order | 不在首版承诺彻底消除 | 真机证据后才能决定是否做更强 native order-out（但不是本 ADR 的首版范围）。 |

## 11. 默认策略与协调者需要确认的问题

### 11.1 建议默认（可由文档/ADR直接支持）

- **模式默认：** 首版实现提交时 `DeckRuntimeMode::Off`；诊断阶段手动 `Diagnostic`；所有 Mock/CI 都是 Off。真机验收全部通过后，才单独切 `Enabled`。
- **唤醒：** `Enabled` 下每个可见、唯一归属的 Space/column 在 candidate stable 后等待 **250 ms**，不把一次 wheel/focus/motion 当成模式切换开关。
- **Deck 进入/退出 hysteresis：** 进入：正溢出或任一 Vertical Oversized；退出：无 Vertical Oversized 且 `viewport - content >= max(24 pt, 2% viewport)`（ADR 0023 `:375-380`）。
- **focus handoff：** active column 的 wheel 默认 true，background column 的 wheel 默认 false，Top/Bottom hotzone/显式 click true；不接受“所有 wheel 都抢 focus”的隐式升级。
- **offset：** 进入 Deck 时保留 `ColumnState.scroll_offset_y` 原值但不写它；退出 Deck 后，以重新派生 content/viewport 的 `scroll_column_into_view` 或 clamp 结果作为 Stack 起点。display reconnect 仍遵循 ADR 0022 的“保留有效 offset、按新 viewport clamp”，不因 Deck 诊断重建而清零 Stack offset。
- **失败重试：** 无 timer-driven implicit replay。Blocked(PresentationUnconfirmed) 只有同一 item 的显式再次选择/retry、新 authored edit、participant/surface/incarnation 合法变化，或 viewport/constraint 从不完整恢复可派生时重建 generation。
- **overview/不可见：** overview 不提交新 mode/frame/raise/focus；不可见 Space 保留期望 selection/geometry 诊断，但第一版不执行 native effect，也不切换 Space。
- **diagnostic-only：** 只有 `Diagnostic` 或关闭 effect gate 时计算/显示；`Off` 不产生 Deck 系统副作用。所有 native write tests 使用 MockWindowApi 证明计数为 0。

### 11.2 需要协调者决策

1. **`PresentationCandidate.members` 的语义**：ADR 的候选描述可读成“active item 的 members”，但 Deck 几何要求所有 Deck item 共用 viewport origin（ADR 0023 `:184-192`）。本方案推荐 batch candidate 覆盖整列所有可呈现 item 的当前 surfaces，focus target 只指 active；需确认不会与已有 future API/测试约定冲突。
2. **Bar 的 production 呈现**：本方案建议 `Off` 完全不显示、`Diagnostic` 显示 `D/D*/!`，`Enabled` 默认仍不常驻显示。是否要让用户长期看到 Deck 模式 badge 需产品确认。
3. **默认启用策略**：是永久 `Off`-by-default 直到下一次发布，还是真机通过后把 `Enabled` 作为默认；本方案只建议代码先 Off，不替发布策略作决定。
4. **normalizer 阈值**：建议首版固定 1.0 个既有归一化单位并按真机微调；若要变成用户配置，属于后续约定，不应在未测情况下暴露任意阈值。
5. **hidden Space 的 effect policy**：本方案第一版“可计算、可记忆、不执行 native effect、不激活 Space”。如果产品希望隐藏 Space 提前写入 Deck frames，必须另行接受当前普通 hidden-Space write protections 与 FocusCoordinator 不可见限制，不应直接放宽。

## 12. 交付前验证清单

本文只产生研究文档，不改实现；以下命令在文档提交前执行：

- [ ] `cargo fmt --all --check`
- [ ] `cargo test -p spool`
- [ ] `cargo clippy`（项目要求的最终门禁；若与任务指定的最小门禁不同，以 CI/AGENTS 为准）
- [ ] `git diff --check`
- [ ] 仅 `docs/research/deck-runtime-integration-plan.md`（必要时 `docs/README.md`）进入提交
- [ ] 不启动 daemon、不修改 launchd、不触碰真实窗口；真机验收属于 Slice E，不属于本次文档提交
- [ ] commit 后 `git status --short` 为空

## 13. 参考的规范与证据

- [AGENTS.md](../../AGENTS.md)
- [Architecture](../ARCHITECTURE.md)，尤其 `:91-103`, `:315-365`, `:704-750`, `:796-818`
- [ADR 0006](../adr/0006-declarative-state-driven-window-management.md), [0007](../adr/0007-explicit-intent-ownership-and-realization.md), [0011](../adr/0011-realization-outcomes-and-alignment.md)
- [ADR 0013](../adr/0013-space-handover-only-native-identity.md), [0016](../adr/0016-native-fullscreen-is-a-window-fact.md), [0017](../adr/0017-the-strip-is-a-scrollable-surface.md), [0022](../adr/0022-columns-are-vertically-scrollable-content-surfaces.md), [0023](../adr/0023-axis-fit-and-stack-deck-presentation.md)
- `src/axis_fit.rs`, `src/presentation.rs`, `src/deck.rs`, `src/deck_input.rs`
- `src/ecs/layout.rs`, `src/ecs/height_intent.rs`, `src/ecs/window_frame.rs`, `src/ecs/scroll.rs`, `src/ecs/focus.rs`, `src/ecs/write.rs`, `src/ecs/params.rs`, `src/ecs/systems.rs`, `src/ecs/native_space.rs`, `src/ecs/reconcile.rs`, `src/ecs/tiled_visibility.rs`
- `src/manager/windows.rs`, `src/manager/padding.rs`, `src/position.rs`
