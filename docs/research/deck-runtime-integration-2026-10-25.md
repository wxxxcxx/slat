# Deck runtime 接入落地方案

状态：设计方案，基于 `main@3d4427226b11a0279845af6c50ee1912cadb69f4`，2026-10-25。本文只做研究/设计，尚未实现，也尚未进行真机验收。本文不把 ADR 0023 或当前纯切片当成 runtime 已存在；`src/axis_fit.rs`、`src/presentation.rs`、`src/deck.rs`、`src/deck_input.rs` 目前都由 `src/main.rs:18,26-27,42` 编入 crate，但没有 ECS、AppKit 或窗口写入接入。

## 0. 结论与边界

1. **保留现有 authored layout 路径。** `LayoutStrip` 仍拥有每个 Native Space 的列、StackItem、宽度/高度 intent；Deck 只读它，不修改宽度、高度策略、权重、成员关系或 Native Space 成员关系。ADR 0023 已明确 Deck/raise/focus 是 `PresentationOnly`，且不能进入 alignment/adoption（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:205-247`, `:481-488`）。
2. **新增每 Space 的 presentation 所有者。** 每个持有 `LayoutStrip` 的实体同时持有 `DeckPresentationSet`；其中按 `ColumnId` 保存一个 `ColumnPresentation` 及其证据 witness。状态天然绑定 `WorkspaceId`/Native Space 和该 strip 的父 Display，不放进全局单例，也不跨 Display/Space 共享。witness 必须包含全局 `StripOffset` 的 `(origin, revision)`；`StripOffset` 的 origin 与 revision 必须是同一个私有字段组件、只能经同一个 `set_origin`/command API 一起变化。首版选择“offset revision 改变 → 整条 strip 的所有列 generation 失效并重新投影”，不做未经验证的纯平移 fast path。
3. **先纯计算、后 native effect。** 第一阶段只生成只读 `DeckSnapshot`、更新诊断和 Bar 标记；不写 `DesiredWindowFrame`、`PresentedWindowFrame`、`StripOffset`、`FocusCoordinator`，不调用 raise/focus/set-frame。只有 `DeckRuntimeMode::Enabled` 且 effect gate 为 Ready 时才创建 target transaction。
4. **Deck 不沿用普通 authored frame commit 的失败解释。** 普通 `DesiredWindowFrame -> PresentedWindowFrame -> commit_window_frame` 最终会把 frame round 绑定到 layout intent（`src/ecs/systems.rs:1379-1455`, `src/ecs/reconcile.rs:347-419`），失败可进入 alignment。Deck frame write 必须走 `PresentationOnly` 专用提交器；类型闸门之外还要在调度和调用图上隔离，否则一个运行时分支就足以误触 alignment。
5. **复用，而不是复制，既有 FocusCoordinator；但 Deck 效果必须只有一个所有者。** Deck 在所有相关 member frame 稳定后，才由 `DeckEffectExecutor` 通过现有 explicit focus trigger 请求一次 raise/focus；只从 `FocusCoordinator` 的 confirmed/untracked/unknown 与 activation outcome 收束 transaction。不得直接调用 `WindowApi::focus_with_raise`。Deck handoff 期间，普通 autocentering 必须按焦点 entity gate；普通 tiled stacking 则必须在纯 `StackingPlan` 构造时按**每个 candidate entity**排除 Deck-owned item，不能只看焦点列。Deck executor 拥有该列的 frame、raise/focus 与 z-order intent。
6. **首版不承诺只显示一个视觉表面。** 透明窗口、AX 可访问性、z-order、Mission Control 和命中测试仍是真机风险；首版只用普通 geometry + raise/focus，不引入 screenshot、minimize、window order-out、跨表面身份匹配或几何身份推断（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:466-479`）。
7. **首版的 Deck input 是 single-active-display 功能，不是多 Display 路由。** 当前 `ActiveDisplay`/`ActiveStrip` 是 `Single`（`src/ecs/params.rs:81-93`; `src/ecs/scroll.rs:31-43`, `:472-526`），不能从代码上推出多 Display 已可路由。第一版只在 pointer 明确命中 `ActiveDisplayMarker` 所拥有、且带 `ActiveWorkspaceMarker` 的 strip 上启用 Deck input/effect；非 active Display 不产生 Deck selection、normalizer、frame、raise 或 focus。多 Display Deck 需要另立 slice 和 API，不在本次接入中暗示完成。

## 1. 当前代码事实与接入缺口

### 1.1 已有可复用能力

| 能力 | 当前事实 | 可复用部分 |
| --- | --- | --- |
| Space/Layout | `LayoutStrip` 以 `WorkspaceId`、`Column`、`ColumnState` 表达布局；每个 strip 一个 Native Space，`NativeSpace` 是 strip 组件（`src/ecs/layout.rs:893-925`, `src/ecs/native_space.rs:36-59`, `:1885-1897`） | Space 归属、ColumnId/StackItemId、结构 revision、经 checked API 取得的当前 viewport |
| Width/Height intent | `WidthIntent`、`HeightPolicy`、`StackItemState` 保持 authored intent；native range 只进入约束（`src/ecs/layout_intent.rs:22-70`, `src/ecs/height_intent.rs:21-44`） | 原始 requested/effective 高度、列槽宽和诊断 |
| Native constraints | `NativeWindowSizeRange::{Unknown,KnownUnbounded,Known}` 每窗口一份；首次读取和 2 秒刷新在 `src/ecs/triggers.rs:1532-1549` 与 `src/ecs/layout.rs:324-373` | 读取生命周期、`KnownUnbounded` 与 missing/unusable 的区分原则 |
| Padding | WindowApi 的 frame 是 padded frame；`native_frame`/`native_size`/`native_origin` 是唯一转换（`src/manager/padding.rs:1-76`） | 每个 member 只做一次 `2 * padding` 的 slot 换算 |
| AxisFit | `project_axis`、按成员转换、axis merge 和 `i64` 边界已实现（`src/axis_fit.rs:177-297`, `:299-367`） | Deck 的 width/height 分类与 effective（不重写 intent） |
| Deck geometry | `derive_column_geometry` 从信任的 slot 值派生 Stack/Deck-Fill/Deck-Oversized、active completeness 与 projection chain（`src/deck.rs:155-216`） | 唯一 Deck 几何派生入口 |
| Presentation | `ColumnPresentation` 已建模 selection、settlement、transaction、generation、frame/focus budget、late completion 与 PresentationOnly 闸门（`src/presentation.rs:1303-1360`, `:1696-1804`, `:1900-2330`） | 每列状态机；不要新写第二套状态机 |
| Deck input | `VerticalInputNormalizer`、`DeckSelectionPlan`、`DeckTargetRequest` 已实现（`src/deck_input.rs:155-245`, `:488-574`） | wheel/hotzone 归一化、selection 过滤、request_focus 位 |
| Display input routing | `ActiveDisplay` 和 `ActiveStrip` 都依赖 `Single<... With<ActiveDisplayMarker/ActiveWorkspaceMarker>>`（`src/ecs/params.rs:81-93`; `src/ecs/scroll.rs:31-43`） | 只能作为 single-active-display 输入边界；首版 Deck 不从 active strip 猜测其他 Display 的事件归属 |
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
11. **`StripOffset` 没有 revision，且“唯一 writer”约定与当前代码不符。** `StripOffset` 只有 public `Origin` 字段，`render` 会把该 offset 加到每个窗口的投影上（`src/ecs.rs:488-499`; `src/ecs/render.rs:179-219`）。虽然 `set_strip_offset` 声称是唯一 writer（`src/ecs.rs:746-756`, `:790-795`），`display_viewport_changed` 仍在 `src/ecs/layout.rs:646-673` 直接改 `.0`，而外部 resize adoption 在 `src/ecs/window_geometry.rs:585-601` 直接改 `.0.x`；strip spawn 也直接构造初值（`src/ecs.rs:853-866`）。Deck 若只给 `set_strip_offset` 增量 revision，会漏掉这两条生产写入路径，产生 ABA/旧 readback 被当成新代的错误。首版必须把 origin/revision 合成一个私有字段状态，列出并迁移全部 writer；禁止保留 offset-only 兼容入口，见 §2.2/§3.2/§6.3。
12. **普通 stacking 的 gate 不能按焦点列决定。** `TiledStacking::plan` 从整条 strip 生成 `bottom_to_top`，`bottom_to_top` 会遍历所有列并保留 selected native tab（`src/ecs/focus/stacking.rs:66-80`, `:242-279`），`raise_strip` 随后对整份计划执行 raise（`:116-171`）。因此“焦点不在 Deck 列就放行整条 strip”会在混合 Stack + Deck 中 raise Deck-owned item。过滤必须在 `StackingPlan` 还是纯值列表时逐个 candidate 完成，见 §6.4。
13. **`Display::viewport` 会对不可表示输入静默回退。** `checked_viewport` 在 overflow、负 Dock 或非正尺寸时返回 `None`，但 `viewport` 会 `unwrap_or_else(safe_area)`（`src/manager/display.rs:187-241`）。Deck 若走后者，会在 Dock/padding 无法表示时继续用另一个矩形生成 frame，且 witness 看不出输入已被替换。所有 Deck viewport 采集必须使用 checked 路径并把 `None` 变成显式 Unknown/Blocked，见 §3.1/§6.3。
14. **多 Display 输入当前没有可执行归属。** scroll 直接取 `ActiveDisplay` 与 active strip，hotzone 虽按 point 找 Display，但最终仍只处理 active workspace（`src/ecs/scroll.rs:472-526`; `src/ecs/mouse.rs:75-123`）。在 per-Display router 存在前，Deck 只能按 §5.0 做明确限制，不能声称现有 `Single` 路径支持多 Display。
15. **lease 退出不会自动唤醒普通 Present/Commit。** `present_window_frames` 只处理 `With<WindowFrameMotion>`（`src/ecs/present.rs:144-157`），而普通 commit 由 `Changed<PresentedWindowFrame>` 或 marker 触发（`src/ecs/systems.rs:110-116`）。移除 `DeckWindowLease` 本身不满足这两个条件，必须显式插入 `DeckExitReconcile` 并唤醒 normal motion/commit；同时 `observe_external_window_geometry` 必须先更新 `ObservedWindowFrame`，只阻断 authored adoption/alignment/普通覆盖（`src/ecs/window_geometry.rs:215-283`）。
16. **纯 presentation 的 stable 判定早于本文的 readback 语义。** 当前匹配样例会立即写入 `stable_observation`，全部 member 有值就 `publish_stable_frames`（`src/presentation.rs:2017-2048`），并不要求最终 5 s checkpoint。运行时必须选择并实现 §6.3 的统一策略；旧文档的“250 ms/1 s/5 s 都匹配才 stable”与现有实现不一致。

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
| 全局 strip 位置 | strip 实体上的 `StripOffset { origin, revision }` 私有字段组件 | 全部 writer 只经 `set_origin`；origin 与 revision 在一次可变借用内同步更新，Deck 只读同一快照并纳入 witness/ticket |
| 每个 Space 的 Deck 状态 | strip 实体上的 `DeckPresentationSet` | 与 strip 同生共死；detach 后保留，reparent/display 变化只失效 generation |
| 每列状态机 | `DeckPresentationSet.columns[ColumnId].presentation: ColumnPresentation` | 列存在期间保留 selection memory；列删除/split 后由新 `ColumnId` 建新项 |
| 每列已发布几何/滞回 | 同一 binding 的 `committed: Option<DeckCommittedGeometry>` | 只由稳定点更新；不写回 layout |
| wheel remainder | 同一 binding 的 `normalizer: Option<VerticalInputNormalizer>` | 只服务当前 Deck 模式；离开 Deck/列丢失/display reconnect 时清空 |
| generation witness | 同一 binding 的 `witness` | 保存 viewport、display、structure、participant、incarnation、constraint revision 与 `StripOffsetWitness`；不等则失效 |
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
  display_viewport_revision: u64,     // strip-wide; also copied into each ColumnWitness
  last_topology_generation: u64,
  last_mode: DeckRuntimeMode,
}

DeckColumnRuntime {
  presentation: presentation::ColumnPresentation,
  witness: ColumnWitness,
  committed: Option<DeckCommittedGeometry>,
  normalizer: Option<VerticalInputNormalizer>,
  focus_ownership: Option<DeckFocusOwnership>,
}

ColumnWitness {
  strip_entity, display_id, viewport: DisplayViewportWitness, topology_generation,
  structure_revision, width_intent_revision, height_revision,
  participant_set_hash, mode_input_hash,
  strip_offset: StripOffsetWitness,
  members: Vec<MemberWitness>,         // entity + WindowKey + incarnation + NativeSpace + StackItemId
  constraints: Vec<ItemConstraintWitness>,
}

DisplayViewportWitness {
  display_entity: Entity,
  revision: u64,                       // bumped on Known/Unavailable or rect change
  input: Known(IRect) | Unavailable(DisplayViewportUnavailable),
}

DisplayViewportUnavailable {
  MissingDisplay | MissingDockObservation | Unrepresentable,
}

StripOffsetWitness {
  origin: Origin,                      // global x/y used by every target in this witness
  revision: u64,                       // bumped iff origin changes, through the only writer API
}

StripOffset {                          // one component, private fields, no DerefMut
  origin: Origin,
  revision: u64,
}
```

`DeckPresentationSet` 放在 strip 实体而不是 window 或全局 Resource，有三个直接好处：一个 Native Space 恰有一个 strip；detach/reconnect 时可以选择保留状态；两个 Display 同时存在时无论 ColumnId 是否偶然相同都不会共享 presentation。`ColumnId` 在 strip 内部唯一，不能只用 StackItemId 作为列级键。

### 2.2 每列 generation 的生命周期

以下输入变化必须使受影响的旧 generation 失效，并从健康状态重新开始完整的 250 ms；除标为 strip-wide 的 viewport/offset 外，只影响对应列：

- `ColumnId` 对应列被删除后重建、StackItem cohort 被 split，或 `StackItemId` 不再存在；新列用 `ColumnPresentation::new`。
- stack membership/order、`WidthIntent`、`HeightPolicy`、weight、structure revision 或 authored resolved slot 改变（ADR 0023 的固定列表见 `docs/adr/0023-axis-fit-and-stack-deck-presentation.md:354-361`）。
- viewport 的 identity/extent、父 Display、detach/reconnect 或 Native Space 可见性改变。`Display::checked_viewport` 从 `Some` 变为 `None` 时，必须先把当前 strip 上所有列换成 `Blocked(DisplayViewportUnrepresentable)` 或 `Pending(DisplayViewportUnknown)`、取消旧 tickets/focus completion，再把 strip 级 display-viewport revision 递增一次并写入所有列 witness；从不可用恢复为可信矩形时再次递增并建立全新 generation，完整重新等待 250 ms。不可用期间不得生成 Derived/target/frame。
- 任一 constraint participant 的 `WindowKey`、incarnation、NativeSpace、成员集合或 trusted range 改变；未知到已知、已知值变化、变 conflict 或失效同样失效 generation。
- 本列 Deck selection/DeckStep，或显式 focus handoff target 改变。
- Mission Control/Exposé 开始或结束、Space 切换、session 从初始化/退出状态变化。

唯一例外是 `StripOffset` revision：它属于整条 strip，改变时会同时使该 strip 上**所有** Deck 列的 generation 失效。revision 只在 origin 实际变化时递增；重复写入相同 origin 不得制造无意义 invalidation。组件字段必须私有且不得实现 `DerefMut`；唯一变化入口是 `set_origin(next) -> StripOffsetChange { Previous, Unchanged }`，它在一个 `&mut StripOffset` 临界区内比较旧 origin、写入 origin、`checked_add(1)` revision；overflow 不写入并返回 invariant error，绝不能 wrap 后复用旧 ticket。`SpawnCommandsExt::set_strip_offset` 通过这个 API 排队一次写入，并保留当前 `RepositionMarker` 调度语义；读取方只得到 `origin()`/`revision()`。

当前生产 writer 必须全部迁移，不允许保留绕开 revision 的兼容路径：

1. `SpawnCommandsExt::set_strip_offset`（`src/ecs.rs:746-756`, `:790-795`）：改为调用同一 `set_origin`；scroll、autocenter、layout clamp 等既有 caller 继续经此。
2. `display_viewport_changed`（`src/ecs/layout.rs:603-681`）：两个 direct assignment（`:660`, `:672`）改为对 query 中 `&mut StripOffset` 调 `set_origin`；每 strip 每轮最多提交一次最终值。
3. 外部 resize adoption（`src/ecs/window_geometry.rs:552-601`）：`:600` 的 `strip_offset.0.x = next_x` 改为构造完整 `Origin::new(next_x, current.y)` 后调 `set_origin`；不要分轴直接写。
4. strip 初始化（`src/ecs.rs:853-866`）：只经 spawn API 的统一 constructor 创建 `revision: 0` 的状态；不得由其他系统替换整个组件。测试 fixture 也使用 constructor，不用 struct literal 或 `insert(StripOffset(..))`。

验收的可编译性约束比运行测试更强：`StripOffset` 字段私有、无 `Default`、无 `DerefMut`、模块外无 constructor，代码里除统一 API 外不得出现 `.origin =`/`.0 =`/`StripOffset {`。因此“只改 offset 不改 revision”的系统在类型层面不可表达；任何重新引入都迫使 review 修改组件 API，而不是留下隐蔽旁路。`ColumnWitness` 的 origin/revision 必须来自同一次读取；readback ticket 同时携带二者。ABA（A(rev 0) → B(rev 1) → A(rev 2)）必须因 revision 不同使 rev 0/1 ticket 全部 stale。首版明确采用“失效并重新投影”，不做纯平移 fast path；若未来要做，只能保留同一 generation/authority，重写所有受影响 member 并重新走完整 readback。

offset 批处理顺序必须固定且可重放：一个 strip reducer 先按 column ordinal、再按 `ColumnId` 排序所有受影响列；先对所有列发 `ReplaceGeneration(StripOffsetChanged)` 并取消旧 ticket/focus completion，再统一记录新 `StripOffsetWitness`；等完整 250 ms 后按同一顺序建立候选和发写。每个旧 generation 的最后 stable native frame 只保留为诊断/最后已知物理状态，不能发布成新 target 的 `StablePresentation`；同一 window 若因错误列归属出现两次，整批进入 invariant error 而不是任选一列。

只重置“稳定计时”，不使当前 frame transaction 失效的输入：同 generation 的 write/retry、`ObservedWindowFrame` 的短暂 motion/抖动、focus submission 的进度、以及**其他列**的 focus 改变。其他列 focus 只更新全局 `FocusedActive`，不能重置本列 250 ms（ADR 0023 `:328-329`, `:363-369`）。

`Witness` 的变化必须由一个 reducer 在一次批处理里合并。若当前 transaction 在 `Applying/AwaitingFrame/AwaitingFocus`，先发 `PresentationEvent::ReplaceGeneration(cause)`；下一稳定点再 `begin_target`。如果只是 constraint unknown，按 §1.3 的新 pending-state API 原地停在 Pending，不递增 generation。

## 3. 数据流：从 LayoutStrip 到 native frame 和 focus

### 3.1 输入 snapshot

每帧的 Deck snapshot builder 读取以下 ECS/native 输入，但不修改布局：

1. strip：`Entity + LayoutStrip + NativeSpace + ChildOf(Display) + StripOffset { origin, revision } + VisibleNativeSpaceMarker/ActiveWorkspaceMarker`。`NativeSpace.id` 与 `strip.id()` 必须相等；不相等时本 Space 只进入诊断错误，不生成 target。`origin`/`revision` 只能一起从同一个组件快照读取；不得把 `set_strip_offset` 之外的 writer 视为已迁移。见 `src/ecs.rs:488-499`, `:746-756`, `:790-795`; `src/ecs/native_space.rs:36-59`, `src/ecs/layout.rs:893-925`。
2. Display：只调用 `Display::checked_viewport(dock, config)`（或改名后的等价 checked API），而不是 `Display::viewport`，更不能用成员 frame 推断。父 Display 尚未可解析、Dock observation 尚不完整时记 `Pending(DisplayViewportUnknown)`；Display 存在但 checked API 返回 `None` 时记 `Blocked(DisplayViewportUnrepresentable)`。`None` 绝不能再调用 `safe_area()`/`viewport()` 取得替代值；当前 fallback 事实见 `src/manager/display.rs:187-241`。只有 `Some(viewport)` 才写入 `DisplayViewportWitness::Known` 并继续 snapshot/geometry。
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
   - `Blocked(ConstraintConflict)` / `Blocked(UnsupportedConstraint)` / `Blocked(Unrepresentable)` / `Blocked(DisplayViewportUnrepresentable)` → 保留最后 stable native frame，冻结本列新效果；viewport 不可表示时连 `ColumnGeometryInput` 都不构造，不能出现 Derived 或 target。
   - `InvalidInput` → 视为实现不变量错误：`error!` + 诊断，不把它伪装成用户布局冲突，也不提交 frame；保存 last stable，停止本列新效果直到 witness 变化。
5. 纯 geometry 的 frames 是**局部 padded slot rectangles**。发给 WindowApi 前必须使用同一 `ColumnWitness.strip_offset` 同时计算 `x = offset.origin.x + rect.x`、`y = offset.origin.y + rect.y`；不得在生成候选后重新读取实时 `StripOffset`，否则同一 generation 的 member 可能使用不同全局原点。`WindowApi` 自己通过 `native_frame/native_size` 反向去掉 padding（`src/manager/padding.rs:44-76`; `src/manager/windows.rs:976-1005`），绝不能在这里再减一次。每个 target/ticket 记录该 witness 的 revision；与当前 revision 不等时不得写。

Deck 模式的 width 仍是普通列槽宽：如果 merged min 大于当前槽，先扩大有效槽并依赖横向 `StripOffset`；只有单列有效宽超过整条 viewport 才是 summary Horizontal Oversized。纵向每个可适配 item 请求完整 viewport；max 形成 Slack；oversized item 从顶部锚定；所有 item 共用 top-left origin（ADR 0023 `:194-203`, `:184-192`）。

### 3.3 选择、target 和写入

1. `ColumnSelection` 由本列 remembered selection、confirmed focus visit、DeckStep 或 fallback 更新；非焦点列的 DeckStep 可以单独走到 Settled，不等待全局 focus（ADR 0023 `:460-464`）。
2. 将纯 snapshot 转成 `PresentationCandidate`。本方案建议 candidate 的 frame `members` 覆盖**该列所有 Deck item 的当前可呈现 surfaces**，而 `focus_target` 只指向 active item 的代表 surface。原因：Deck 要让所有 stack item 共享 viewport origin，不能让 inactive item 留在旧 stack 坐标；native tab 的 inactive member 仍参与 constraint merge，但不作为独立 frame write，只有当前 presenting surface 可写（`src/manager/windows.rs:162-179`, `:1243-1245`）。这一点需要协调者确认，见 §11。
3. 目标进入 `ColumnPresentation::begin_target`；若列只有 selection 变化，仍建立 `PresentationOnly` 新 generation。250 ms quiet 后产生 `ReadyToApply`，`issue_frame_writes` 生成每个 member 的 `FrameWrite`（`src/presentation.rs:1696-1748`）。
4. Deck 专用 executor 只消费 `FrameWrite`，不消费 layout renderer 的普通 target。每个 write 附一个 `DeckWriteTicket`，校验 strip、column、item、`NativeMemberKey`、incarnation、当前 NativeSpace、`StripOffset { origin, revision }`、`DisplayViewportWitness.revision/input`、`is_presenting()`、当前 availability、没有 reassign/fullscreen/visibility 冲突。当前 viewport 不是 `Known` 或 revision 不同，ticket 直接 stale；不得重新调用 fallback `Display::viewport` 补帧。
5. 写 frame 成功后，只报告 `FrameWriteResult::Applied`；AX 暂时错误报告新的 `Uncertain`；只有 definitive AX refusal 报告 `Refused`。`WindowApi::set_frame` 的返回值不是 stable success evidence；后续 250 ms/1 s/5 s readback 仍必须执行（ADR 0023 `:425-433`, `:437-458`）。具体稳定语义见 §6.3。
6. 所有 member 的同一 generation 的**最终 checkpoint matching sample** 都满足 target 后才能发布 `StablePresentation`。若任一 member identity 不再匹配，或 ticket 的 `StripOffset` revision/viewport revision 已过期，旧 ticket/readback 只能是 observation，不能完成新 generation（`src/presentation.rs:1976-2064`, `:2333-2402`）。
7. 当 `stable` 已发布且 `request_focus=true`，才产生 `FocusSubmission`；executor 调用现有 `SpawnCommandsExt::focus_entity(entity, true)` / `FocusWindow`，而不是 `focus_with_raise`。只有 `FocusCoordinator` 的 confirmed focus 精确匹配 item/surface/incarnation 时，pure transaction 才进入 Settled（`src/ecs/focus.rs:684-734`, `:899-989`, `:1044-1189`）。
8. 没有 focus handoff 时 frame 稳定即可 Settled；保持全局 focus 不变。显式 handoff failure 保持最后 stable native frame 和 `FocusCoordinator` 的 confirmed focus，不写猜测 frame、不调用 adoption/alignment。

### 3.4 与普通 frame pipeline 的互斥和显式退出

这是落地时最容易出错的一条；lease 不是“把普通 observation 一起关掉”的开关。

- `DesiredWindowFrame` 继续表示**authored layout 目标**（`src/ecs/window_frame.rs:17-23`; `docs/ARCHITECTURE.md:91-103`）。Deck transaction 不修改它；`DeckWriteTicket` 绑定 `PresentationOnly { presentation_generation }` 的 target。
- 带 `DeckWindowLease` 的 window：普通 `present_window_frames` 不推进 `PresentedWindowFrame`，普通 `commit_window_frame` 不写 authored frame，Render 仍可更新 `DesiredWindowFrame`/`Position` 作为退出后的目标；不得用 spring 覆盖 Deck target。
- **不能整体跳过 `observe_external_window_geometry`。** 该函数是 `ObservedWindowFrame` 的唯一外部事实入口；lease 期间仍必须先执行它的 identity lookup 和 `update_frame`，把观察写入 `ObservedWindowFrame`（`src/ecs/window_geometry.rs:215-283`）。在观察写入后，如果 window 仍有 lease，只跳过 floating projection、`WindowGeometrySettling::record`、authored position/bounds/desired/presented 覆盖和 adoption/alignment。这样 Deck readback、用户拖动或应用自身移动都保留真实 observation，但不会改写 authored intent。
- `DeckWindowLease` 至少记录 `{strip, column, presentation_generation, strip_offset, display_viewport_revision, observation_revision_at_acquire}`。Deck executor 是唯一同时调用 `WindowApi::set_frame/update_frame` 的 Deck 路径；普通 authored commit 仍是普通路径的唯一 writer。任何普通 focus/raise/stacking 也不能把带 lease 的 Deck item 当作 authored overlay。
- **显式退出唤醒。** 不能只移除 lease 等待“下一帧自动接管”：`present_window_frames` 只查询 `With<WindowFrameMotion>`（`src/ecs/present.rs:144-157`），commit 又由 `Changed<PresentedWindowFrame>`/marker 触发（`src/ecs/systems.rs:110-116`）。退出必须在受控 window 上安装一次性 `DeckExitReconcile { lease_generation, offset_revision, observation_floor }`，然后由 `DeckEffectExecutor` 在同一事务中：取消旧 ticket；把 `PresentedWindowFrame` 从当前可信 `ObservedWindowFrame` 作为 spring 起点（没有 observation 时保留原 Presented 并显式诊断）；插入/更新 `WindowFrameMotion`；让下一次普通 Render/Present/Commit 读取未改写的 `DesiredWindowFrame` 完成收敛。确认普通 path 已消费该唤醒后删除 marker，不能留下永久 spring。
- **adoption quiet/revision gate。** lease 退出后，Deck 期间最后一批 readback 仍可能晚到。每个受控 window 的 `DeckExitReconcile` 保存 `observation_floor`；只有 lease 结束后新 revision 的 observation，且连续安静达到普通 `WindowGeometrySettling` 规则，才可重新进入 adoption/alignment。旧 Deck readback、lease 期间产生的 observation 和 `<= observation_floor` 的事件都只能作为 `ObservedWindowFrame`/诊断，不能建立 authored edit。退出时还需要重新 clamp Stack offset（§11.1），但不得把旧 Deck target 当作 external edit；offset 和 viewport 的重新 clamp/派生也必须经统一 writer，不能直接改字段。

这样保持 ARCHITECTURE 的“normal commit 只消费 Presented”不变量（`docs/ARCHITECTURE.md:749-750`），同时不把 `PresentedWindowFrame` 的多个生产者混在同一个 window 上，也不丢失 Deck 期间的 native observation。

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
| 父 Display/Dock observation 尚未可解析，或 `Display::checked_viewport` 的输入事实还不完整 | `Pending(DisplayViewportUnknown)`；取消未完成 ticket/focus，不构造 geometry，不产生 frame |
| Display 存在但 `Display::checked_viewport` 返回 `None`（overflow、负 Dock、非正尺寸等） | `Blocked(DisplayViewportUnrepresentable)`；不调用 `safe_area` 回退，不产生 Derived/target/frame |
| bounded interval `min > max` | `Blocked(ConstraintConflict)` |
| padding/负值/checked arithmetic/final i32 conversion 失败 | `Blocked(Unrepresentable)` |
| 原有 API 明确标为 unsupported/coupled，无法表达为独立区间 | `Blocked(UnsupportedConstraint)` |
| 无 eligible focus/switch target | transaction `Failed(TargetUnavailable)`，settlement 仍 Pending，不清 stable/confirmed focus |
| geometry input 结构错误（空 items、重复 item、active 不在 items） | 内部 invariant error：不新写 frame，保留 last stable，等待 witness 变化；不伪装为 Conflict/Oversized |
| write 暂时无 readback 或 motion | `Pending(FrameInFlight)`，同 generation readback/retry |
| final stable mismatch / definitive refusal / budget exhausted | `Blocked(PresentationUnconfirmed|PresentationRefused)`；`PresentationOnly` 不 alignment/adoption |

几何比较只用 slot rect；native readback 继续使用现有 ±1 点等价（`src/presentation.rs:117-126`）。不得用 frame 相近、AX anchor 相近、同尺寸或相邻坐标建立窗口/tab identity；连续性只来自 ADR 0013 的 Space handover（`docs/adr/0013-space-handover-only-native-identity.md:5-36`）。

## 5. 输入接入

### 5.0 首版多 Display 限制（明确不支持）

首版不实现跨 Display 的 Deck input router。当前 `ActiveDisplay` 同时依赖唯一的 `ActiveDisplayMarker` Display 和唯一的 `ActiveWorkspaceMarker` strip（`src/ecs/params.rs:81-93`），`scroll_strip` 又直接使用这组 `Single` 参数决定 viewport、offset 和目标 strip（`src/ecs/scroll.rs:472-526`）。因此现有代码只回答“当前 active display 是什么”，不能回答“某个 pointer/scroll/hotzone 属于哪个 Display 的哪个 Space”；本方案不把这两件事混为一谈。

第一版的强制边界：

1. Deck input 分支先找到包含当前 pointer 的 `Display`。hotzone 自带 point，已有 point→Display→active workspace 模式（`src/ecs/mouse.rs:75-99`）；但 `Scroll/Swipe/TouchpadDown` 事件本身没有 point（`src/events.rs:267-279`），所以新增一个只记录 pointer 的 `DeckInputRouteCache { point, display_entity, topology_revision }`：由 pointer-carrying `MouseMoved/MouseDown/MouseDragged/HotzoneClick` 更新，由 scroll/hotzone 系统只读；它不是第二个垂直 delta reader。cache 缺失、Display topology/`ActiveDisplayMarker` 改变、或 point 无法归属时，本帧丢弃 Deck branch，不能回退到 active strip 猜测。WindowApi/native cursor API 若后续接入，也必须经主线程 wrapper，不能让该 cache 成为第二套 native FFI。
2. 只有该 Display 带 `ActiveDisplayMarker`，其 active strip 带 `ActiveWorkspaceMarker`，并且两者是父子关系时，才允许 Deck selection/normalizer 更新。point 命中非 active Display、Display 归属不明或 strip 归属不明时，Deck branch 产生“unsupported_multi_display”诊断并消费/丢弃该 DeckStep；不得把 delta 送到另一个 Display 的 strip。
3. effect gate 也使用同一条件：非 active Display 上不创建/延续 Deck lease，不 set-frame、不 raise、不 focus；`Diagnostic` 可以只读显示 snapshot，但 `Enabled` 的 native effect 为零。
4. `ActiveDisplayMarker` 改变时，旧 Display 上已有 Deck lease 进入 §3.4 的显式 exit reconcile，旧 generation 失效并取消 readback completion；新 active Display 从自己的 strip 重新等 250 ms，不迁移任何 presentation/normalizer/generation。
5. `src/ecs/params.rs` 的 `Single` 保持不动，作为首版限制证据；`src/ecs/deck_runtime.rs` 保存 `DeckInputRouteCache`，`src/ecs/scroll.rs` 加 Display/active-strip 归属 gate，`src/ecs/mouse.rs` 更新 point cache 并加同样的 active-display gate。`src/ecs/focus.rs` 的 autocenter 仍按 focused entity 的 Deck ownership gate；`src/ecs/focus/stacking.rs` 则按每个 candidate entity 的 lease/presentation ownership 过滤，不能复用 autocenter 的 focused-column 判断。真正支持多 Display 需要把 cache 提升为 per-display `DeckInputRoute`/query，并补 scroll/hotzone/focus/stacking 的 per-display 测试；列入后续 slice，不在 Slice B 假装完成。

### 5.1 wheel：一个 reader，按列模式分流

`scroll_strip` 已经是同一 frame 内唯一读取 `InputEvent::Scroll/Swipe/TouchpadDown` 的系统（`src/ecs/scroll.rs:305-341`, `:472-623`）。不要新增第二个 `MessageReader` 来消费同一批垂直 delta。将现有函数改成 `DeckInputRouter`：

1. 保留 `read_gesture_input`、`swipe_sensitivity` 和 `SwipeGestureDirection` 作为唯一归一化来源；得到每帧聚合的 horizontal/vertical delta。
2. 先取 `DeckInputRouteCache` 中最近 pointer point（若有 pointer event 则同帧更新），找到 Display 和该 Display 的 active strip；若该 Display 不是 `ActiveDisplayMarker`，按 §5.0 丢弃 Deck branch，不读取另一个 Display 的 `DeckPresentationSet`。在 active Display 内，用现有 `find_window_at_point -> strip.index_of` 找到命中列；若命中不到窗口但 `FocusCoordinator` 有该 strip 的 focused active，可用该列作为有明确归属的 fallback。不能用几何最近邻猜身份。
3. 查 `DeckPresentationSet` 的 committed/raw mode：
   - Stack：继续现有 `scroll_column_under_cursor`，写 `ColumnState.scroll_offset_y`；
   - Deck-Fill/Deck-Oversized：把 `vertical_delta` 作为 `RawVerticalInput::ScrollDelta` 喂给**该 ColumnId 自己的** `VerticalInputNormalizer`，最多产生一个 `StepDirection`。消费垂直 delta，不写 `scroll_offset_y`，水平 delta 继续走既有 `StripOffset`。
4. 默认归一化阈值使用 `VerticalInputConfig::new(1.0, direction)`，因为现有 scroll normalizer 的测试基线就是 1.0（`src/deck_input.rs:802-835`）；方向和 `swipe_gesture_direction` 一致。阈值需要在真机校准，但不能让 delta 大小一次跳过多个 item。
5. normalizer 生命周期绑定 `(display, strip, ColumnId, committed mode)`：进入/离开 Deck、列重建、display reconnect、ActiveDisplay 改变、overview 开始、transaction Blocked 时清空；方向反转由 normalizer 自身清空 remainder。不能用一个全局 accumulator，否则一列的剩余量会驱动另一列或另一个 Display。
6. 当前列 transaction 不是 Selecting/Settled 时，DeckStep 被消费但不排队；`Blocked` 只允许显式 retry/新 generation，不能让 timer 自动重放（ADR 0023 `:410-413`, `:456-458`）。

### 5.2 hotzone

`hotzone_click_trigger`（`src/ecs/mouse.rs:69-125`）保持水平导航和 Stack 垂直导航。它已经按 point 找到 Display/active workspace，但还要增加 §5.0 的 `ActiveDisplayMarker` 检查；只有 active Display 上命中的 focused-active 列处于 Deck 时替换 Top/Bottom：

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
  -> 新 witness（含 StripOffset revision；必要时 invalidate generation）
  -> Selecting + 250 ms quiet
  -> Applying (PresentationOnly)
  -> frame write per presentable member
  -> same-generation readback at 250 ms / 1 s / 5 s
  -> all members match at the final scheduled checkpoint (stable)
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
- 所有 target/ticket 都携带同一快照的 `StripOffset { origin, revision }` 与 `DisplayViewportWitness { revision, Known(IRect) }`；任一输入变化只能走 §2.2 的整 strip invalidation/重投影，旧 generation 的 readback 绝不能完成新 target。

### 6.2 authority 传播

- 每个 Deck `FrameWrite` 的 authority 固定为 `IntentAuthority::PresentationOnly { presentation_generation }`；retry/readback 只能 `FrameWrite::retry` 继承同一 authority（`src/presentation.rs:1204-1242`）。
- Deck executor 的 API 不接收 `AuthorizedEdit`/field binding，也不调用 `sync.bind_frame_intent`、`RealizationAlignments.record`、`LayoutStrip::set_width_intent`、`set_height_policy`、`set_height_weight_for_alignment` 或 external adoption。
- 新增 `DeckWindowLease` 只阻断普通 authored adoption/alignment 和普通 frame 覆盖；`window_geometry::observe_external_window_geometry` 仍必须运行并更新 `ObservedWindowFrame`（`src/ecs/window_geometry.rs:215-283`）。Deck 期间的 observation 只记录事实，不能直接形成 authored edit；退出时用 `DeckExitReconcile` 的 `observation_floor` 和 quiet/revision gate 隔离旧 readback，详见 §3.4。
- 最终 mismatch 即使显示了一个稳定 frame，也只能进入 `FinalMismatch` 诊断并 `Blocked(PresentationUnconfirmed)`；如果 authority 不是 authored，`IntentAuthority` 类型上没有 alignment gate，runtime 也必须没有 fallback 分支。
- 首次实现测试必须覆盖“Deck write 失败后 authored intent revision/weight 不变，`RealizationAlignments` 无新记录，`adopt_*` 未被调用”。

### 6.3 readback 与 retry

- Deck executor 使用完整 `set_frame(target)`，因为它要把所有 member 放到同一个 padded frame；不能复用 `write_window_frame` 的“只 move/height-only”优化来把多个点击写成不同目标。`set_frame` 的返回 frame 只作为本次 native call 的 readback/diagnostic，不单独证明稳定。
- 每次 write 后建立 `DeckWriteTicket { generation, member, write_generation, target, strip_offset, display_viewport_revision, next_probe }`。按 `PresentationBudget::frame_readback_offsets`（250 ms、1 s、5 s）调用 `WindowApi::update_frame`，把 identity 转换回带 probe index 的 `FrameObservation` 喂给同一 `ColumnPresentation::handle`；不可提前消费，不可在晚到的旧 generation、旧 `StripOffset` revision 或旧 viewport revision 上完成新 transaction。
- Display viewport 的失败是 generation 输入变化，不是 frame mismatch。`checked_viewport` 返回 `None` 时：先把当前 `ColumnPresentation` 的全部未完成 ticket/focus completion 标为 stale，取消 pending frame/focus intent，进入 `Blocked(DisplayViewportUnrepresentable)`（尚无明确 Display/Dock observation 时为 `Pending(DisplayViewportUnknown)`），保留 last stable native frame/confirmed focus 仅作诊断；本代不产生 Derived/candidate/target/new frame。恢复为 `Known(rect)` 时递增 viewport revision、`ReplaceGeneration(DisplayViewportRestored)`，从完整 250 ms 静置重新 settle。任何旧 generation 的晚到 readback 只能更新 `ObservedWindowFrame`，即使其矩形与新 viewport 偶然相同也不能完成新代。
- AX 暂时错误：报告 `Uncertain`。状态机必须把 `Uncertain` 视为“本次 native 调用未确认、但允许后续 readback”，而不是 frame success；definitive AX refusal 才报告 `Refused` 并进入 `PresentationRefused`。没有可信 sample 时保持 `AwaitingFrame`，由 state machine 的 bounded retry 决定下一 attempt。
- 多成员 item 只重试尚未 stable 的 member；任一 member 的 identity changed、NativeSpace changed 或 incarnation changed → 旧 ticket 无效，整个列进入新 generation/Pending 或 Blocked，不使用旧读回“补齐”。
- 失败时 `StableNativePresentation` 和 `FocusCoordinator.confirmed_entity()` 都必须保留；不要为了回到 Stack 写一帧猜测的 layout target。只有用户显式 retry/新证据生成新 generation，或关闭 Deck 效果并走 §3.4 的受控 lease exit，才允许普通 pipeline 再次接管。
- **首版选择的稳定语义是“最终 checkpoint 的首个 matching sample”。** 不是连续 stable interval，也不是首个 matching sample 就发布。`PresentationBudget::frame_readback_offsets` 的三个 checkpoint 都必须被调度；前两个 matching 只记为 `matching_probe` 诊断，不能设置可发布的 `stable_observation`。只有当全部 member 的第三（最终）checkpoint sample 在同一 generation/offset revision 下 identity 与 frame 都匹配时，才一次性发布 `StablePresentation`。最终 checkpoint 的 missing 继续 `AwaitingFrame` 并进入 bounded retry；最终 checkpoint 的稳定 mismatch 才是 `FinalMismatch`。
- **现有实现不满足上述策略，必须改最小状态机 API。** 现在 `handle_frame_readback` 在任意 probe 匹配时写 `attempt.stable_observation`，全部 member 有值立即 `publish_stable_frames`（`src/presentation.rs:2017-2048`）；这是首个 matching sample 语义。接入要实现 probe-indexed ingress（如 `FrameReadbackSample { probe_index, observed_at, result }`），并只允许 `probe_index == frame_readback_offsets.len()-1 && matched` 设置最终 stable；不得让 elapsed time 跨过未调度的 checkpoint 或把 late sample 冒充 final sample。若产品以后要求连续 interval，则另立 API/ADR，不在本方案里混用两套语义。
- 测试用虚拟时刻：249 ms 早到拒绝；250 ms matching 只记录、不 Settled；1 s matching 仍不 Settled；5 s 前最后匹配但不发布；5 s 最终 matching 才发布；5 s missing 不发布错误 stable；5 s mismatch 进入 FinalMismatch；5 s 后/旧 generation 的 late observation 只更新 `ObservedWindowFrame`/诊断，不能完成新 target。focus 阶段仍按 ADR 0023 的 250 ms/1 s/5 s 和 250 ms conflict stability，不与 frame 的“最终 checkpoint”混为一套。

### 6.4 Focus side-effect 与 z-order ownership

Deck transaction 期间的普通 focus side effect 不能“确认后再说”或全局关闭；必须按 item/column 精确 gate：

- `DeckEffectExecutor` 是该列 frame write、raise/focus request 和 z-order intent 的唯一所有者。它只在同一 generation 的最终 checkpoint frame 全部 stable、且 `request_focus=true` 时，发一次现有 `FocusWindow` trigger；第一版 `DeckZOrderPlan` 只包含该 handoff 的目标 item/surface，不创建 Deck-wide native order-out，也不在 frame stable 前 raise 旧 active。
- `autocenter_window_on_focus` 在 `Added<FocusedMarker>` 时会调用 `scroll_into_view` 并改写 `StripOffset`（`src/ecs/focus.rs:773-832`）。若被聚焦 entity 属于有 `DeckFocusOwnership` 的 Deck 列，必须在入口处 return，不能写 Stack offset；该 marker 绑定 `DeckEffectExecutor` 的 generation，并在 confirmed/blocked/exit 后随列生命周期清理。Stack/Settled 或非 Deck 列保留原 autocenter 行为。
- `reconcile_tiled_stacking`/`raise_strip` 会在 focus 改变后遍历整条 strip 并 raise 重叠窗口（`src/ecs/focus/stacking.rs:66-80`, `:116-171`, `:204-279`）。普通 stacking 的 eligibility 必须按**每个 candidate entity**判断，而不是在 reconcile 入口只判断 focused entity 属于哪一列：`is_deck_owned(candidate)` 为真时，在构造纯 `bottom_to_top`/`StackingPlan` 的 `retain` 阶段就移除该 candidate；后续 `overlapping_raise_order` 和 `raise_one` 只能消费已过滤的值计划。不得先放入计划、调用 `raise_one` 后再修正，也不得因为焦点在普通 Stack 列就放行整条 strip。
- `is_deck_owned(entity)` 至少满足任一条件：entity 有 live `DeckWindowLease`；或通过当前 `StackItemId`/`ColumnId` 解析到该 strip `DeckPresentationSet` 中处于 Deck presentation ownership 的 item。native tab 的 ownership 属于整个 StackItem，必须影响当前 selected representative，不能让 dormant/非呈现 member 的 lease 差异产生旁路。焦点在 Stack、Deck 或 floating 时都执行同一 candidate 过滤；焦点本身被排除时普通 plan 可以为空，不能为了凑 anchor 把 Deck-owned item 加回。焦点仍是普通 Stack item 时，非 Deck candidate 的既有列/tab 顺序和 raise 行为保持不变。
- Deck 的 z-order 只由上述 `DeckZOrderPlan` 和一次 focus handoff 表达。普通 stacking 对 Deck-owned item 的 native raise 计数必须恒为 0；非 Deck item 的既有 stacking 保留，不能用一个“整条 strip 跳过”标志让普通 Stack 回归。
- `FocusCoordinator` 仍是 native focus admission/confirmed/activation 的唯一 coordinator；Deck executor 只拥有“何时、对哪个 Deck generation 发请求”的 intent ownership，不复制其 readback 状态机。Deck handoff 聚焦导致 `project_confirmed_focus`/`FocusedMarker` 更新是允许的；autocenter 按 Deck ownership 截断，普通 z-order 按 candidate ownership 截断，不能用一个只按焦点列选择的 gate。
- 验收要同时覆盖：Deck handoff 前后 `StripOffset` 的 origin/revision 不变；混合 Deck + Stack strip 在焦点位于 Stack/Deck/floating、存在多 native member 与 native tab 时，普通 stacking 对任何 Deck-owned item 的 raise 都是 0，同时 focus 在普通 Stack item 的既有列/tab 顺序与 raise 次数不退化；`request_focus=false` 时上述计数全为 0。

## 7. 观测、诊断和 Bar

### 7.1 第一阶段诊断字段

`spool space layout inspect --source spool --show presentation`（名称可落在 `Resource::SpaceLayout` 的 valid path）至少输出：

- Space：`space_id`, `display_id`, `display_active`, `visible`, `viewport_state`（`known`/`unknown`/`unrepresentable`）, `viewport`, `display_viewport_revision`, `topology_generation`, `strip_offset`, `strip_offset_revision`, `runtime_mode`, `effect_eligibility`, `input_scope`（首版为 `active_display_only`）。
- Column：`column_id`, ordinal/kind, `layout_participants`, `constraint_participants`, `focus_switch_participants`, `mode_raw`, `mode_committed`, `mode_hysteresis`, `summary`, `active`, `selection`, `selection_reason`, `focused_active`, `focus_owner`（`ordinary`/`deck`）。
- Transaction：`generation`, `settlement`, `reason`, `transaction`, `quiet_since_ms`, `write_attempts`, `next_probe`, `stable_policy`（`final_checkpoint_match`）, `last_stable_native`, `blocked_since_ms`, `authority`（始终 `presentation_only`）。
- Evidence：每个 member 的 `window_id`, `incarnation`, `native_space`, `surface_presenting`, `range`（unknown/known_unbounded/known/min/max）, `padding`, `padded_evidence`, `merge_source`;
- Projection：`axis_fit` 每一步的 `available/requested/effective/fit`，`projection_chain`, `requested_height`, `stack_content_height`, `effective_column_width`, `oversized_axes`。
- Failure：`unknown`/`conflict`/`unrepresentable`/`display_viewport_unrepresentable`/`invalid_snapshot`、`strip_offset_changed`、`unsupported_multi_display`、last stable frame、last confirmed focus、以及“未执行 native effect”的原因。

建议在 `src/inspection/spool.rs:209-227` 的 layout row 中增加 `presentation` 子对象，在 `crates/shared_types/src/inspection.rs:452` 和 :456-507 增加该 selection path。`session` 的 Spool source 可加 `presentation` 摘要，但 Native source不得伪造对应数据（现有 focus 路径的边界是同样原则，`src/inspection/spool.rs:339-404`）。

### 7.2 tracing

使用专用 target `spool::deck`，只在状态变化/attempt 产生记录，避免每帧刷屏：

- `deck_snapshot_change`：space/column/generation, mode, selection, participant counts, evidence outcome；
- `deck_generation_invalidated`：cause、old/new generation、witness diff；
- `deck_strip_offset_changed`：strip/old/new offset/revision、受影响 columns、批处理顺序；
- `deck_display_viewport_changed`：display、old/new revision、known/unavailable、cause、受影响 columns；
- `deck_input_route`：point、display、active/owned、strip、column、accepted/unsupported_multi_display；
- `deck_effect_gate`：ready/deferred, overview/visibility/ownership/initializing reason；
- `deck_frame_write`：generation/member/write attempt/target/result/elapsed；
- `deck_frame_readback`：probe offset、target/observed、identity match、result；
- `deck_focus_submit` / `deck_focus_readback`：existing FocusCoordinator version、outcome、surface/incarnation；
- `deck_focus_side_effect_gate`：autocenter suppressed 记 focused entity/列；stacking suppressed 记每个被排除的 candidate entity/item/原因。混合 Deck + Stack 中即使焦点在普通 Stack 列，Deck-owned candidate 也必须留下 suppression 记录；非 Deck candidate 不能被误标为 suppressed；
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
- `src/ecs.rs`（模块/plugin、调度顺序、`DeckRuntimeMode` resource；把 `StripOffset` 改成私有 origin/revision 状态并保留唯一 command writer）。
- `src/ecs/layout.rs`、`src/ecs/window_geometry.rs`（只做 writer migration：`display_viewport_changed` 与外部 resize adoption 改走统一 `set_origin`，不改变既有 offset 数值决策）。
- `src/presentation.rs`（仅修 ID 域和新增保留 generation 的 pending API；若本 slice 不做状态机可先只加 snapshot 类型）。
- `src/inspection/spool.rs`、`crates/shared_types/src/inspection.rs`（只读 `presentation` selection）。
- `src/bar/model.rs`、`src/bar/state.rs`、`src/bar/runtime.rs`（诊断字段/标记；必要时 `appkit.rs` 渲染小标记）。
- `src/tests/deck_runtime.rs`、`src/tests/display.rs`、`src/tests/window_state_sync.rs`、`src/tests/interaction.rs`、`src/tests.rs`（注册测试模块）；必要时 `src/tests/mocks.rs`。

**checklist：**

- [ ] 每个 strip 只创建一个 `DeckPresentationSet`；Space/Display detach/reconnect 后状态不复制到另一个 strip。
- [ ] `StripOffset` 的 origin/revision 是同一私有字段组件；`set_strip_offset`、`display_viewport_changed`（`src/ecs/layout.rs:660`, `:672`）和外部 resize adoption（`src/ecs/window_geometry.rs:600`）全部经唯一 `set_origin` API，字段直写/`DerefMut`/offset-only setter 不存在。
- [ ] `ColumnWitness` 从同一次组件读取同时记录 `StripOffset.origin` 与 revision；origin 改变会建立新一代候选，重复写同值不 bump，ABA 改变仍产生新 revision，旧 generation/readback ticket 不得完成新 target。
- [ ] Display snapshot 只接受 `Display::checked_viewport` 的 `Some`；`None` 映射为 `Pending(DisplayViewportUnknown)`/`Blocked(DisplayViewportUnrepresentable)`，不读取 `safe_area()` fallback，不产生 Derived/candidate/target/frame。
- [ ] 首版 active-display gate 明确：非 active Display 可诊断但不产生 Deck effect，`input_scope=active_display_only` 可在 inspect 中读到。
- [ ] `ColumnId`、`StackItemId`、`WindowKey`、`WindowIncarnation`、`NativeSpace` 在 snapshot 中有完整 provenance；无 u64→u32 截断。
- [ ] 三组 participant 分开生成；native tab 的 inactive member只进 constraint set。
- [ ] 每个 member 的 padding 只加一次；Unknown/Conflict/Unrepresentable 分别可见。
- [ ] `DeckRuntimeMode::Off/Diagnostic` 下 MockWindowApi 的 set_frame/reposition/resize/focus/raise 计数全为 0，`DesiredWindowFrame`、`PresentedWindowFrame`、`StripOffset`、`FocusedMarker` 均不因诊断变化。
- [ ] `spool space layout inspect --source spool --show presentation --json` 能区分 raw 与 committed mode、Pending/Blocked、selection/focused-active。
- [ ] Bar 在 Off 下逐像素/快照不变；Diagnostic 只多标记。

**测试矩阵：**

- 两列同 Space、两 Display/Space 同 ColumnId 不串状态；
- `set_strip_offset`、`display_viewport_changed` 的 translation/first-observation、外部 resize adoption 三组 writer 测试都断言 revision 恰好 +1；同值写入不 bump；A→B→A 产生三次 distinct witness；旧 revision ticket 在 ABA 后仍 stale；
- offset-only 路径的类型/静态检查：模块外不能构造/替换 `StripOffset`，不存在 public mut accessor；code review/脚本保证无 `.origin =`、`.0 =`、struct literal 旁路；
- `StripOffset` 改变前后 target 全局 x/y 重新计算；所有受影响列按稳定顺序失效，旧 generation 的 stable 不被发布成新 stable；
- `checked_viewport=None` 不产生 Derived/target/frame；恢复 `Some` 时 viewport revision 改变并走新 generation；旧 generation late readback 不生效；
- 两个 Display 的 snapshot 不共享 runtime；非 active Display 的 Deck effect eligibility 为 false，active Display 切换触发旧 display 的 exit 状态；
- 正常 Stack / Deck-Fill / Deck-Oversized / Slack / Horizontal Oversized；
- 多成员同 item：一个 Unknown 使 item Unknown；两个 bounded merge 为 max(min)/min(max)；一个 unbounded + 一个 bounded 取 bounded；已知 min>max 为 Conflict；
- unknown range bootstrap、known→unusable 保留 prior、incarnation change 使 prior 失效、late old observation 被丢弃；
- minimized/hidden/fullscreen/floating/unavailable/ordered-out 的 participant membership；
- diagnostic system repeated frames 不重复推进 generation、不写布局。

**回滚/开关：** `DeckRuntimeMode::Off` 仍保留模块但不运行 snapshot，或 `Diagnostic` 只读；删除/禁用 plugin 不改变现有行为。`StripOffset` 迁移和 checked viewport 采集是 witness 的不可分割前置，不能以“兼容旧 writer”方式部分回滚；若失败，整体 revert Slice A 的该提交，并确认普通路径仍由原唯一入口写 offset、没有留下双 writer。回滚后不得写回任何 Deck frame。

**验收证据：** Mock write counters 为 0；`cargo test -p spool -- deck_runtime::`、inspect JSON 样例、Off/Diagnostic Bar 截图和日志。

### Slice B：Deck input integration（无 native raise）

**目的：** 将 wheel/hotzone 分流到 per-column selection state，验证 Stack 行为不变，但不产生 frame/focus/raise。

**可修改文件：**

- `src/ecs/deck_runtime.rs`（selection reducer、normalizer ownership、focus request bit、`DeckInputRouteCache`）。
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
- [ ] point 所属 Display 不是 `ActiveDisplayMarker`、或无法建立 point→Display→active strip 归属时，Deck step/normalizer 更新为 0，且不借用 active strip；这是首版明确限制，不是多 Display 已支持。
- [ ] transaction active/Blocked 时输入被丢弃/拒绝，不排队；其他列仍可 Settled。
- [ ] 本阶段任何路径都不调用 `FocusWindow`、`set_frame`、`reposition`、`resize`，Mock 计数为 0。
- [ ] 进入 Deck 不写 Stack offset；退出时状态尚未接 native也要保留 selection memory。

**测试矩阵：**

- 一 notch 一步；一次大 delta 仍一步；阈值 remainder；方向反转；NaN/inf discarded；
- 两个 Deck 列各自 normalizer 不串；切回 Stack 后 normalizer 清空且 offset writer 恢复；
- 非 active Display 的 scroll/hotzone 不更新 Deck normalizer/selection、不移动 active Display 的 strip；ActiveDisplay 切换后旧 Display normalizer 清空；
- 没有 pointer cache、pointer cache 已因 topology/ActiveDisplay 改变失效、或 cache point 落在非 active Display 时，`Scroll/Swipe/TouchpadDown` 的 Deck branch 全部丢弃；不会用 active strip 的 viewport 解释该 delta；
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
- `src/ecs/window_geometry.rs`（lease 期间仍更新 `ObservedWindowFrame`；在 observation 之后 gate authored projection/settling/adoption；`DeckExitReconcile` 的 observation revision/quiet barrier）。
- `src/ecs.rs`（Deck executor 的 PostUpdate/Update ordering）。
- `src/ecs/layout.rs`（只在需要暴露 raw requested width/height adapter 时添加只读 helper；不得替换现有 realization）。
- `src/tests/deck_runtime.rs`、`src/tests/window_frame_architecture.rs`、`src/tests/native_range_bootstrap.rs`、`src/tests/column_intent.rs`、`src/tests/height_intent.rs`、`src/tests/display.rs`。

**checklist：**

- [ ] 只有 `Enabled` + Ready + visible/owned/current-surface 才调用 set_frame；Off/Diagnostic 全为 0 次。
- [ ] 所有 frame target 携带 `PresentationOnly`；普通 `sync.bind_frame_intent` 仅对非 Deck window 调用。
- [ ] 每个 member 只用当前 `WindowKey+incarnation+NativeSpace`；handover/incarnation 变化使 ticket stale。
- [ ] 每次 write 的 target/ticket 记录同一快照的 `StripOffset { origin, revision }` 与 `DisplayViewportWitness { revision, Known(IRect) }`；任一 revision 改变时所有受影响列取消旧 ticket，重新等待 250 ms 并重算全局 frame。
- [ ] `Display::checked_viewport=None` 时不产生 Derived/candidate/target/frame/write/focus；当前 generation 进入 `Pending(DisplayViewportUnknown)` 或 `Blocked(DisplayViewportUnrepresentable)`，恢复可信 viewport 后建立新 generation 并重新 settle。
- [ ] readback 按 §6.3 的最终 checkpoint 语义：250 ms/1 s matching 只记录，5 s 最终 matching 才发布；早到 sample、missing final 和旧 generation/offset sample 都不发布错误 stable。
- [ ] 多成员部分成功只 retry 未稳定 member；单成员失败不发布部分 stable。
- [ ] 最终失败时 authored `WidthIntent`/weight/policy 和 `RealizationAlignments` 不变；最后 stable native frame/confirmed focus保留。
- [ ] 退出 Deck/关闭 mode 后，`DeckExitReconcile` 显式唤醒普通 `WindowFrameMotion`/Present/Commit；不依赖“移除 lease 自动接管”。旧 Deck ticket/readback 不写新 generation。
- [ ] lease 期间 `ObservedWindowFrame` 仍记录外部/Deck readback；authored position/desired/presented、`WindowGeometrySettling` 和 adoption 被阻断；退出 barrier 后的 fresh quiet observation 才恢复 adoption。
- [ ] 普通 Stack 布局、非 Deck window、floating/fullscreen/transfer 不回归。

**测试矩阵：**

- 单/多 member 全部 Applied 且三次 readback；249 ms 前 early sample 拒绝；250 ms/1 s matching 不发布；5 s 最终 matching 发布；5 s missing 不发布；5 s final mismatch 进入 FinalMismatch；
- AX transient -> Uncertain -> later match；definitive refusal；timeout -> 3 attempts -> Blocked(PresentationUnconfirmed)；
- offset 改变前后的 frame target 重新计算；旧 offset/generation late readback 不能完成新 target；没有写过的 member 阻止整列发布错误 stable；
- display viewport 不可表示时不产生 Derived/target/frame，in-flight tickets 全部 stale；恢复为可信 viewport 后 viewport revision 改变、新 generation 重新走 250 ms/最终 checkpoint；旧 generation late readback 即使数值匹配也不发布 stable；
- 两条 direct offset writer 迁移后的 system test 都使 revision +1；同值不 bump；A→B→A/rev 0 ticket 在新 target 上无效；不存在 offset-only setter 的 review/静态检查通过；
- lease 期间外部 move 只更新 `ObservedWindowFrame` 不 adoption；移除 lease 后 `DeckExitReconcile` 唤醒普通 convergence；旧 Deck readback 在 barrier 后不能被当作 external edit；
- late readback after new generation -> observation only；旧 incarnation 同 WinID 拒绝；
- 一个 item oversized/另一个 Fill，member max Slack；横向 oversize + 纵向 Deck 独立；
- 多 Display 中 active strip 可 Settled，非 active strip 的 Deck write/focus 计数为 0；ActiveDisplay 切换走旧 lease exit、不共享 generation；
- `PresentationOnly` final mismatch 无 alignment/adoption；authored control case 仍走原 alignment；
- existing `cargo test -p spool -- window_frame::`、`native_range_bootstrap::`、`column_intent::`、`height_intent::`。

**回滚/开关：** `Enabled` 是唯一开启 write 的 mode；把模式置回 `Diagnostic` 时走 `DeckExitReconcile` 而不是裸移除 lease：保留最后 observed frame，显式安装 `WindowFrameMotion`/one-shot present，并保留 adoption barrier，待普通 pipeline 收敛后才恢复完整 observation adoption。回滚门：关闭 mode 前先递增/替换 generation、取消所有未完成 ticket/focus，再允许普通 pipeline 接管；不得以 `safe_area` fallback、写回旧 geometry 或保留旧 offset ticket 来“修复”失败。若 viewport 失败仍出现任一 Deck frame/write，本 slice 不得启用。

**验收证据：** Mock request order/attempt/readback logs、`ObservedWindowFrame` 时间序列、authored revision/alignment diff 为零、Stack regression tests。

### Slice D：raise/focus transaction

**目的：** 仅在 frame stable 后，复用现有 FocusCoordinator 完成一次可选 raise/focus；失败不伪造 active/global focus。

**可修改文件：**

- `src/ecs/deck_runtime.rs`（FocusSubmission -> FocusWindow bridge、ack/outcome reducer）。
- `src/ecs/focus.rs`（crate-private typed `FocusActivationSnapshot`/accessor；`autocenter_window_on_focus` 对 `DeckFocusOwnership` 列显式 suppress；只暴露，不改变 Stack 路径）。
- `src/ecs/focus/activation.rs`（若需要把既有 250 ms/1 s/5 s probes映射为 typed readback event）。
- `src/ecs.rs`（focus trigger/system order）。
- `src/ecs/focus/stacking.rs`（在纯 `bottom_to_top`/`StackingPlan` 构造阶段按 candidate 的 `DeckWindowLease`/presentation ownership 排除 Deck item；不要复制 stacking policy，也不要在 `raise_one` 后补过滤）。
- `src/tests/deck_runtime.rs`、`src/tests/native_focus.rs`、`src/tests/focus_read_path.rs`。

**checklist：**

- [ ] `request_focus=false` 永不触发 FocusCoordinator；全局 focus 保持不变。
- [ ] `request_focus=true` 只有在所有 member stable 后才触发一次；没有第二个 AXRaise/focus retry。
- [ ] Deck handoff 的 `Added<FocusedMarker>` 不触发 autocenter、不改 `StripOffset`；普通 tiled stacking 在构造纯计划时排除每个 Deck-owned candidate，不 raise 任何 Deck item，Deck z-order 只来自 `DeckZOrderPlan`。
- [ ] 混合 Deck + Stack strip 中，无论焦点在 Stack item、Deck item 还是 floating window，普通 stacking 对 Deck-owned item 的 raise 都是 0；焦点为普通 Stack item 时，非 Deck candidate 的既有列/tab 顺序与 raise 行为不变。gate 不是“focused entity 是否在 Deck 列”，也不是整条 strip 全局关闭。
- [ ] native tab 的 presentation ownership 按整个 StackItem 解析；多 native member/tab 中任一 current selected representative 都不能通过 tab member 差异绕过过滤。
- [ ] 提交前 visibility/application/Space 不可用时保持 AwaitingFocus unsubmitted；Mission Control 也不消耗 submission deadline。
- [ ] 只有 matching confirmed `WindowKey+incarnation+item` 完成 transaction；`active_requested`/AXRaise 返回值不伪造。
- [ ] 250 ms 内单次冲突不判失败；稳定竞争、definitive refusal、5 s exhausted 进入 Blocked(PresentationUnconfirmed/Refused)。
- [ ] 5 s 后 late matching focus 只作为新的普通 observation；可无重写收束，不能自动重放旧 write。
- [ ] failure 保留 confirmed focus 与 stable native frame；不切回旧 active、不改 authored intent、不 adoption。

**测试矩阵：**

- focused-active wheel/hotzone -> one focus submission；background wheel -> zero；
- frame pending时没有 focus request；frame failure时没有 raise；
- Deck handoff 前后 `StripOffset` origin/revision 不变；混合 Deck 列 + Stack 列在焦点位于 Stack/Deck/floating 时，MockWindowApi 对任何 Deck-owned item 的 raise 计数恒为 0；
- native tab（多 native member）和普通 Stack 多 item 混合场景下，普通 stacking 只对非 Deck candidate 生成原顺序计划；焦点在 Stack item 时既有 Stack 内部 raise 顺序/次数与 baseline 一致；
- 先构造计划再 raise 的顺序测试/trace 证明 Deck candidate 在 `bottom_to_top` 的纯值 `retain` 阶段消失，`raise_one` 从未收到 Deck-owned entity；
- focus coordinator blocked -> no ack/no timeout consumption；overview -> deferred；confirmed other -> stable conflict；exhausted -> Deck blocked；
- same surface/incarnation match；wrong tab/surface/incarnation no completion；handover only via Space leave/join；
- another column Settled while this awaits focus；late match after timeout；machine explicit retry only.

**回滚/开关：** `DeckRuntimeMode::Diagnostic` 保留 selection/frame computation 但不发 FocusSubmission；可由配置立即停用；已有 FocusCoordinator 请求不被 Deck 取消，除非它的 input owner被明确取消/替换。回滚门：不得退回“只看 focused entity/列”的旧 gate；若 candidate 过滤不完整，整体关闭 Deck effect 并 revert 本 slice，同时保留普通 Stack candidate 基线测试。关闭后任何 Deck-owned item 都不能收到普通 stacking raise。

**验收证据：** focus request trace、activation diagnostics、no duplicate AXRaise、confirmed focus timeline、authored intent unchanged。

### Slice E：真机验收与默认启用

**目的：** 在有真实窗口、透明窗口、Mission Control、z-order 和多 Display 的条件下验证首版 active-display-only 边界；在此之前保持默认 `Off`。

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
- [ ] 多 Display + 多 Space：pointer/scroll/hotzone 只在 active Display 开启 Deck；非 active Display 的 Deck write/focus/raise 为 0；ActiveDisplay 切换触发旧 lease exit，不共享 presentation/normalizer/generation。完整的每 Display Deck 输入留作后续 slice，不能把本项写成已支持。
- [ ] StripOffset 在普通 horizontal scroll、autocenter、display reconnect（translation/first observation）和外部 resize adoption 下变化：每条 writer 路径都使 revision 前进，所有受影响列 250 ms 后重投影；A→B→A 后旧 ticket 不留下错误 stable，普通 Stack offset 仍按 ADR 0022 clamp。
- [ ] Dock/padding/overflow 导致 `Display::checked_viewport=None` 时没有 Deck Derived/target/frame/write；恢复可信 viewport 后新 generation 重新 settle，恢复前的 late readback 不生效。
- [ ] 混合 Deck + Stack strip 中，焦点分别落在 Stack、Deck、floating，覆盖多 native member/native tab：普通 stacking 对 Deck-owned item raise 为 0；普通 Stack 内部顺序/z-order 与 baseline 一致。
- [ ] user-minimized/hidden/fullscreen/floating/order-out；不自动 unminimize/order-in；fullscreen 离开 strip，退出后走普通 admission。
- [ ] z-order、AXRaise、hit-test、transparent background、max Slack/oversized edge slop。
- [ ] app 拒绝完全相同 frame、动画中 readback、长期无响应；每次都停在 stable native/confirmed focus，有可读诊断。

**验收证据：**

- 每个场景的原生窗口/space/tab 输入、`spool space layout inspect --source spool --show presentation --json`、`spool session inspect --source spool --show focus --json`、`RUST_LOG=info,spool::deck=debug,spool::focus_diagnostics=debug`；
- 前后 frame/轨迹、点击命中、AX/cg 观察、失败时的 Blocked 证据；
- 任何写入只来自 Deck executor 或 authored executor，不能从日志中出现“diagnostic mode + set_frame”。

**回滚/开关：** 保持 `DeckRuntimeMode::Off` 可即时关闭；配置解析失败或版本不支持必须 fail closed 到 Off/Diagnostic，不能猜测启用。默认启用改动单独提交并可 revert。停止验证进程前记录 PID/日志，保留 `DeckExitReconcile` 的 adoption barrier；不得为了回滚写回旧 geometry 或迁移 launchd。真机回滚门：出现 offset writer 未 bump、offset-only 直写、viewport fallback 后仍出 frame、或普通 stacking raise 任一 Deck-owned item，立即判定 Slice E 失败、保持默认 Off，回滚候选提交，不能以诊断标记掩盖。

## 9. 与现有实现的冲突与保留/替换决策

| 冲突点 | 当前实现 | 决策 |
| --- | --- | --- |
| ADR 0022 column scroll | `scroll_strip` 直接写 `ColumnState.scroll_offset_y`，focus 可继承（`src/ecs/scroll.rs:343-457`, `:512-623`） | **保留 Stack 路径**；只在 Deck-Fill/Deck-Oversized 分流到 Deck input。`ColumnState.scroll_offset_y` 不删除，Deck 不写它。退出 Deck 后按新 content/viewport 重新 clamp，不保留 Deck 的“无滚动”。 |
| ADR 0017 strip offset | `StripOffset` 是全局 strip offset，普通 render 读取它（`src/position.rs:67-117`, `src/ecs/render.rs:179-219`）；当前只有 public `Origin` 且无 revision，`set_strip_offset` 之外还有 `display_viewport_changed` 与 resize adoption 两条 direct writer（`src/ecs.rs:488-499`, `:790-795`; `src/ecs/layout.rs:646-673`; `src/ecs/window_geometry.rs:585-601`） | **保留 offset 所有权并改成私有 origin/revision 状态**。全部 writer 经唯一 `set_origin` API，Deck 不写该状态或 position mode；每列 witness/ticket 绑定同一快照。任一 offset 变化使整条 strip 的所有 Deck 列失效、取消旧 readback、250 ms 后重算全局 frame；offset-only 路径不可表达。 |
| Display viewport | `Display::viewport` 在 `checked_viewport=None` 时静默使用 `safe_area()`（`src/manager/display.rs:187-241`） | **Deck 只消费 checked API**：Unknown/Unrepresentable 进入显式 settlement，不产生 Derived/target/frame；恢复时新 generation，旧 readback 隔离。 |
| existing hotzone/focus | Top/Bottom 是 `vertical_neighbour` + explicit focus（`src/ecs/mouse.rs:105-123`） | Stack 保留；Deck 替换为 DeckStep。Left/Right 保持列导航。不能因 Deck mode 改变全局 focus policy。 |
| `DesiredWindowFrame` realization | 普通 pipeline 以 Render→Diff→Present→Commit 写 authored target（`src/ecs/window_frame.rs:17-35`, `src/ecs/systems.rs:1379-1592`） | **普通 authored/Stack/floating/default path 不变**。Deck 作为 `PresentedWindowFrame` 的 effect-only projection + lease，被普通 Present/Commit skip；不把 Deck 当 authored target，不写入 layout intent。`observe_external_window_geometry` 仍运行并更新 `ObservedWindowFrame`，只阻断 adoption/alignment/普通覆盖。 |
| LayoutStrip mutation-only visible state | 现有 authored edits/commit有 visible/owned 临时限制（`docs/ARCHITECTURE.md:80-111`; `src/ecs/systems.rs:1381-1407`） | **不在 Deck 中扩大写权限**。Deck state 可在不可见 Space 计算/保留，但首版 effect gate 只在当前可见/唯一归属 Space 执行；不可见状态不触发 focus/Space 切换。 |
| ADR 0006 declarative separation | 当前 realized frame 会通过 `WindowStateSync` 进入 alignment，Mission Control 仍可 postponement（`src/ecs/reconcile.rs:74-95`, `src/ecs/systems.rs:1215-1219`） | Deck 自己的“accepted state”与 native 完成分开：Pending/Blocked 是诊断，可保留 desired selection；Deck write 失败不能改 authored state。普通 authored path 的 ADR 0011 规则不替换，只在 Deck lease 上显式排除。 |
| existing focus outcome | FocusCoordinator 已有 250 ms/1 s/5 s 和 one-submission（`src/ecs/focus.rs:1044-1189`; `src/ecs/focus/activation.rs:9-135`）；`autocenter_window_on_focus` 会改 offset（`src/ecs/focus.rs:773-832`），stacking 会遍历整条 strip 生成/raise 计划（`src/ecs/focus/stacking.rs:66-80`, `:116-171`, `:204-279`） | **复用单一 coordinator**；Deck 只加 typed ack/readback，不新造第二套 native focus retry。`DeckEffectExecutor` 拥有 Deck frame/raise/focus/z-order intent；autocenter 按 focused Deck ownership gate，普通 stacking 在纯 plan 阶段按 candidate ownership 排除 Deck item，Stack/非 Deck candidate 保留原行为。 |
| multi-Display input | `ActiveDisplay`/`ActiveStrip` 是 `Single`，scroll 直接使用它们；hotzone 只按 point 选 active workspace（`src/ecs/params.rs:81-93`; `src/ecs/scroll.rs:31-43`, `:472-526`; `src/ecs/mouse.rs:75-123`） | **首版明确 active-display-only**：非 active Display 没有 Deck input/effect，point 归属不明时丢弃而非借用 active strip。完整 per-display router 另列后续 slice。 |
| pure presentation stable | 当前 matching sample 立即记录，全部 member 有值即发布（`src/presentation.rs:2017-2048`） | **首版改为 final-checkpoint matching**：250 ms/1 s 只记录，最终 5 s checkpoint matching 才发布；旧 generation/offset readback 仅 observation。见 §6.3。 |

### 9.1 不得进入旧路径的入口

- `LayoutStrip::set_width_intent`, `set_height_policy`, `set_height_weight`, `set_scroll_offset_y`、Stack/Unstack/Space membership writers：Deck 完全禁止。
- `sync.bind_frame_intent`, `WindowStateSync` alignment、`WindowGeometrySettling` adoption：仅普通 authored/native gesture 路径；`ObservedWindowFrame` 的事实写入不属于禁止项，lease 期间也必须执行。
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
| 多显示器/多 Space | 状态按 strip/WorkspaceId/Display 分离；首版只对 active Display 执行 Deck input/effect，切换 active Display 时旧 lease 显式 exit；detach 保留但不跨 display 复制 | 必须真机；非 active Display 的 Deck 计数必须为 0。完整 per-display input 是后续能力，不是本 slice 承诺。 |
| user-minimized / hidden / ordered-out | 不进 focus/switch；不自动 unminimize/order-in；layout membership 保留 | 必须真机；恢复时重新读 constraint/incarnation。 |
| native fullscreen | 现有 `NativeFullscreen` window fact；离开 strip，平台拥有 frame（ADR 0016） | 必须真机；退出走普通 admission，不混入 Deck。 |
| max Slack / oversized | AxisFit 分类，不把 Slack/Conflict 当 Oversized；oversized 顶部锚定，不造负坐标 sliver | 必须真机；当前测试环境只证明特定负坐标限制，不能外推所有 macOS。 |
| app 拒绝同尺寸/动画 readback | bounded readback + §6.3 final-checkpoint stable/mismatch；不反写 authored intent | 必须真机；只能标 realization failure。 |
| StripOffset 变化 | revision 进入 witness/ticket；整 strip 失效、批处理重投影、旧 readback 隔离 | 必须 Mock + 真机；不能静默留下旧全局 x。 |
| Display viewport 不可表示 | checked API 的 `None` 进入 Unknown/Blocked；不构造 geometry/target/frame，恢复时新 generation | 必须 Mock + 真机；禁止 `safe_area` fallback 后继续 Deck frame。 |
| 混合 Stack + Deck stacking | candidate-level ownership filter，纯 plan 中排除 Deck item；Stack 普通项保持既有顺序 | 必须 Mock + 真机；不能用 focused-column-only gate，不能先 raise 再修。 |
| generation/authority 误用 | typed `PresentationOnly` + lease + tests | 代码审查和 Mock 测试；不能只依赖调用顺序。 |
| 旧残影/z-order | 不在首版承诺彻底消除 | 真机证据后才能决定是否做更强 native order-out（但不是本 ADR 的首版范围）。 |

## 11. 默认策略与协调者需要确认的问题

### 11.1 建议默认（可由文档/ADR直接支持）

- **模式默认：** 首版实现提交时 `DeckRuntimeMode::Off`；诊断阶段手动 `Diagnostic`；所有 Mock/CI 都是 Off。真机验收全部通过后，才单独切 `Enabled`。
- **唤醒：** `Enabled` 下每个可见、唯一归属的 Space/column 在 candidate stable 后等待 **250 ms**，不把一次 wheel/focus/motion 当成模式切换开关。
- **Deck 进入/退出 hysteresis：** 进入：正溢出或任一 Vertical Oversized；退出：无 Vertical Oversized 且 `viewport - content >= max(24 pt, 2% viewport)`（ADR 0023 `:375-380`）。
- **focus handoff：** active column 的 wheel 默认 true，background column 的 wheel 默认 false，Top/Bottom hotzone/显式 click true；不接受“所有 wheel 都抢 focus”的隐式升级。
- **Frame stable：** 首版采用 §6.3 的 final-checkpoint matching；250 ms 是 mode settle，不是 frame stable。frame 在第三 checkpoint 确认，focus 的 250 ms/1 s/5 s 与 250 ms conflict window 仍复用现有 coordinator。
- **输入范围：** 首版只接受 active Display 上有明确归属的 pointer/scroll/hotzone；这里不是多 Display 支持。未来 per-display router 必须单独补 `src/ecs/params.rs`、`scroll.rs`、`mouse.rs`、`focus.rs` 的 query/API 边界和双 Display mock 测试。
- **offset：** 进入 Deck 时保留 `ColumnState.scroll_offset_y` 原值但不写它；退出 Deck 后，以重新派生 content/viewport 的 `scroll_column_into_view` 或 clamp 结果作为 Stack 起点。所有 strip offset 写入都经私有 origin/revision 的 `set_origin`；display reconnect 仍遵循 ADR 0022 的“保留有效 offset、按新 viewport clamp”，不因 Deck 诊断重建而清零 Stack offset。
- **viewport fail-closed：** Deck snapshot/target/ticket 只接受 `Display::checked_viewport` 的 `Some`。`None` 时必须先失效当前 generation/ticket，再显示 Unknown/Blocked；恢复可信矩形才建立新 generation，不允许用 `safe_area` 继续出帧。
- **stacking ownership：** 普通 stacking 在 `bottom_to_top`/`StackingPlan` 的纯值阶段按 candidate 排除所有 `DeckWindowLease`/Deck presentation-owned item；不按焦点列、也不在 native raise 之后过滤。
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
- [ ] `cargo clippy -p spool --all-targets -- -D warnings`
- [ ] `git diff --check`
- [ ] 仅 `docs/research/deck-runtime-integration-2026-10-25.md` 与 `docs/research/README.md` 进入提交；`docs/README.md` 已通过 research 子索引链接，无需扩大总索引
- [ ] 不启动 daemon、不修改 launchd、不触碰真实窗口；真机验收属于 Slice E，不属于本次文档提交
- [ ] commit 后 `git status --short` 为空

### 12.1 实现与真机操作的硬约束

- 所有 AppKit/CoreGraphics 调用必须在主线程（`AGENTS.md:30`）；Deck executor/readback 只能通过 `WindowApi`/既有 native manager seam 调度，不能把 `objc2`/AX 调用挪进 worker、Lua thread 或普通 async task。
- 不得执行 `cargo clean`；它破坏项目依赖的增量缓存（`AGENTS.md:70-75`）。
- 修改文件不会热替换正在运行的 daemon。若未来获得授权做 Slice E 的 live verification，必须按已建立的 daemon 工作流停止旧进程/服务、重新构建并按 README 的 `spool service stop` → `spool service reinstall` → `spool service start` 更新（`README.md:331-335`）；不得假设保存源码或 `cargo build` 后旧 IPC/daemon 已使用新二进制。
- **launchd migration/install 未授权。** 若当前机器只能走已验证的 foreground service path，可记录命令/PID/日志后用 `./target/debug/spool service run` 做限定验证；不执行 `launchctl` migration、不 `service install`、不自动 adopt 未知 service ownership。回滚步骤是先停止该 foreground PID，确认没有探测进程/窗口写入，再恢复此前已授权的服务路径；保留 `DeckExitReconcile` 与 adoption barrier，不写回旧 geometry。
- Mock/CI 验证不得触碰真实窗口；真机证据必须由 Slice E 单独记录，本文继续声明“未实现、未真机验收”。

## 13. 参考的规范与证据

- [AGENTS.md](../../AGENTS.md)
- [Architecture](../ARCHITECTURE.md)，尤其 `:91-103`, `:315-365`, `:704-750`, `:796-818`
- [ADR 0006](../adr/0006-declarative-state-driven-window-management.md), [0007](../adr/0007-explicit-intent-ownership-and-realization.md), [0011](../adr/0011-realization-outcomes-and-alignment.md)
- [ADR 0013](../adr/0013-space-handover-only-native-identity.md), [0016](../adr/0016-native-fullscreen-is-a-window-fact.md), [0017](../adr/0017-the-strip-is-a-scrollable-surface.md), [0022](../adr/0022-columns-are-vertically-scrollable-content-surfaces.md), [0023](../adr/0023-axis-fit-and-stack-deck-presentation.md)
- `src/axis_fit.rs`, `src/presentation.rs`, `src/deck.rs`, `src/deck_input.rs`
- `src/ecs/layout.rs`, `src/ecs/height_intent.rs`, `src/ecs/window_frame.rs`, `src/ecs/scroll.rs`, `src/ecs/focus.rs`, `src/ecs/focus/stacking.rs`, `src/ecs/present.rs`, `src/ecs/window_geometry.rs`, `src/ecs/write.rs`, `src/ecs/params.rs`, `src/ecs/systems.rs`, `src/ecs/native_space.rs`, `src/ecs/reconcile.rs`, `src/ecs/tiled_visibility.rs`
- `src/manager/windows.rs`, `src/manager/padding.rs`, `src/position.rs`
