# Deck runtime 接入落地方案

> **术语注记（2026-10-26）**：本文是带日期的实施计划，写于旧名时期；文中 `Deck`
> 现称 **Column Tabs**（代码前缀 `Tabs`），`DeckFill`/`DeckRuntime` 等名称现为
> `TabsFill`/`TabsRuntime`，配置键为 `column_tabs` / `tabs_runtime`。正文保留原词以保留
> 当时的研究记录，术语映射见 [ADR 0026](../adr/0026-column-tabs-vs-native-tabs.md)。

> **历史状态注记（2026-10-26）：** 本文中的 hotzone 输入方案已由
> [ADR 0025](../adr/0025-visible-sliver-parking.md) 移除；屏幕边缘点击只属于
> native window。以下仅保留原设计推演与历史基线，不再作为现行计划。

状态（2026-10-26 更新）：原稿基于 `main@578d3bc5d4e16fc1fa585818ebc735fb72a31da9`，曾标注为“设计方案、尚未实现、尚未真机验收”；该状态已经过时。当前 `main` 已实现配置模式、平铺资格与浮动、逐列投影、Stack/Deck 几何、Deck 命令、focus/raise 和诊断路径；`deck_runtime` 默认已切换为 `enabled`，显式 `off` 仍保留旧行为。核心真机复测已在 `main@e4842de9ce6a88ed03d3a699632301e584e12c06` 通过，详见[复测报告](../reviews/deck-live-retest-2026-10-26.md)与[结构化断言](../reviews/evidence/deck-live-retest-2026-10-26/structured-assertions.json)。内部 repair 次数、native AppKit tabs 和透明窗口语义仍为 UNVERIFIED；当前行为边界以 [ADR 0023](../adr/0023-axis-fit-and-stack-deck-presentation.md) 和 [ADR 0024](../adr/0024-tiling-eligibility-floating-and-deck-commands.md) 为准。下文保留原设计推演与历史基线，不再表示当前实现状态。

## 0. 结论与边界

1. **先判 tiling 资格，再派生列。** 使用窗口所属 Display 的完整可用 viewport：逐 member 检查任一 native min 超过对应轴即 TooLarge，整项浮动并排除出列/Stack/Deck；即使同轴 sibling 或另一轴 Unknown 也不能吞掉已知超大。没有已知超大但任一轴 Unknown 时才 pending，不能猜 unbounded。生命周期、sticky floating、explicit retile 和 `FloatingReason` 见 [ADR 0024](../adr/0024-tiling-eligibility-floating-and-deck-commands.md) 与 `src/tiling_core.rs:20-258`；pre-merge short-circuit 仍是 planned。
2. **保留现有 authored layout 路径。** `LayoutStrip` 仍拥有每个 Native Space 的列、StackItem、宽度/高度 intent；Deck 只读它，不修改宽度、高度策略、权重、成员关系或 Native Space 成员关系。ADR 0023/0024 明确 Deck/raise/focus 是 `PresentationOnly`，且不能进入 alignment/adoption（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:205-247`, `:481-488`）。
3. **新增每 Space 的 presentation 所有者。** 每个持有 `LayoutStrip` 的实体同时持有 `DeckPresentationSet`；其中按 `ColumnId` 保存一个 `ColumnPresentation` 及其证据 witness。状态天然绑定 `WorkspaceId`/Native Space 和该 strip 的父 Display，不放进全局单例，也不跨 Display/Space 共享。witness 必须包含全局 `StripOffset` 的 `(origin, revision)`；`StripOffset` 必须移进独立私有实现模块，字段不能暴露给 `layout.rs`/`window_geometry.rs` 等 sibling module，不得实现 `Copy`/`Clone`，也不得提供可整体替换组件的公开 conversion/setter；只能由模块内的 spawn constructor 初始化，并由原地原子 `set_origin` 一起更新 origin/revision。所有 `Commands::{insert,try_insert,remove,take,replace}`、world/toolkit clone/reparent 路径都必须排除该组件，需要复制时只能复制只读 `StripOffsetWitness`。首版选择“offset revision 改变 → 整条 strip 的所有列 generation 失效并重新投影”，不做未经验证的纯平移 fast path。
4. **先纯计算、后 native effect。** 第一阶段只生成只读 `DeckSnapshot`、更新诊断和 Bar 标记；不写 `DesiredWindowFrame`、`PresentedWindowFrame`、`StripOffset`、`FocusCoordinator`，不调用 raise/focus/set-frame。只有 `DeckRuntimeMode::Enabled` 且 effect gate 为 Ready 时才创建 target transaction。
5. **Deck 不沿用普通 authored frame commit 的失败解释。** 普通 `DesiredWindowFrame -> PresentedWindowFrame -> commit_window_frame` 最终会把 frame round 绑定到 layout intent（`src/ecs/systems.rs:1379-1455`, `src/ecs/reconcile.rs:347-419`），失败可进入 alignment。Deck frame write 必须走 `PresentationOnly` 专用提交器；类型闸门之外还要在调度和调用图上隔离，否则一个运行时分支就足以误触 alignment。
6. **复用，而不是复制，既有 FocusCoordinator；但 Deck 效果必须只有一个所有者。** Deck 在所有相关 member frame 首次 quick-confirm 后，才由 `DeckEffectExecutor` 通过现有 explicit focus trigger 请求一次 raise/focus；只从 `FocusCoordinator` 的 confirmed/untracked/unknown 与 activation outcome 收束 transaction。不得在任何 ECS 路径直接调用裸 `WindowApi::focus_with_raise`/`raise_without_focus`。所有普通 raise 入口——`StackingPlan`、`RaiseWindow { with_strip: false }`、`focus_entity(..., true)` 和 floating/fullscreen 路径——必须共享 `DeckRaiseFilter`；普通路径的 `raise_one` 只能接收 filter 签发的 opaque `OrdinaryRaiseCandidate`，不存在接收裸 `Entity` 的 raise API。只有 `DeckEffectExecutor` 能在 exact generation/lease 校验后签发 `DeckRaisePermit`。native API 本身也只接受这两类消耗型 permit（或由它们组成的 sealed `FocusRaisePermit`），移除无 permit 的公开 raise 签名；`focus_without_raise` 不 raise，保持独立。Deck handoff 期间，普通 autocentering 仍按焦点 entity gate；普通 tiled stacking 按**每个 candidate entity**过滤，不能只看焦点列。Deck executor 拥有该列的 frame、raise/focus 与 z-order intent。
7. **首版不承诺只显示一个视觉表面。** 透明窗口、AX 可访问性、z-order、Mission Control 和命中测试仍是真机风险；首版只用普通 geometry + raise/focus，不引入 screenshot、minimize、window order-out、跨表面身份匹配或几何身份推断（`docs/adr/0023-axis-fit-and-stack-deck-presentation.md:466-479`）。
8. **首版的 Deck input 是 single-active-display 功能，不是多 Display 路由。** 当前 `ActiveDisplay`/`ActiveStrip` 是 `Single`（`src/ecs/params.rs:81-93`; `src/ecs/scroll.rs:31-43`, `:472-526`），不能从代码上推出多 Display 已可路由。第一版只在 pointer 明确命中 `ActiveDisplayMarker` 所拥有、且带 `ActiveWorkspaceMarker` 的 strip 上启用 Deck input/effect；非 active Display 不产生 Deck selection、normalizer、frame、raise 或 focus。多 Display Deck 需要另立 slice 和 API，不在本次接入中暗示完成。

## 1. 当前代码事实与接入缺口

### 1.1 已有可复用能力

| 能力 | 当前事实 | 可复用部分 |
| --- | --- | --- |
| Space/Layout | `LayoutStrip` 以 `WorkspaceId`、`Column`、`ColumnState` 表达布局；每个 strip 一个 Native Space，`NativeSpace` 是 strip 组件（`src/ecs/layout.rs:893-925`, `src/ecs/native_space.rs:36-59`, `:1885-1897`） | Space 归属、ColumnId/StackItemId、结构 revision、经 checked API 取得的当前 viewport |
| Width/Height intent | `WidthIntent`、`HeightPolicy`、`StackItemState` 保持 authored intent；native range 只进入约束（`src/ecs/layout_intent.rs:22-70`, `src/ecs/height_intent.rs:21-44`） | 原始 requested/effective 高度、列槽宽和诊断 |
| Native constraints | `NativeWindowSizeRange::{Unknown,KnownUnbounded,Known}` 每窗口一份；首次读取和 2 秒刷新在 `src/ecs/triggers.rs:1532-1549` 与 `src/ecs/layout.rs:324-373` | 读取生命周期、`KnownUnbounded` 与 missing/unusable 的区分原则 |
| Padding | WindowApi 的 frame 是 padded frame；`native_frame`/`native_size`/`native_origin` 是唯一转换（`src/manager/padding.rs:1-76`） | 每个 member 只做一次 `2 * padding` 的 slot 换算 |
| AxisFit | `project_axis`、按成员转换、axis merge 和 `i64` 边界已实现（`src/axis_fit.rs:177-297`, `:299-367`） | Deck 的 width/height 分类与 effective（不重写 intent） |
| Tiling qualification | `classify_tiling_eligibility` 按整块 viewport 判定 Eligible/TooLarge/PendingUnknown/Conflict/Unrepresentable，`observe_tiling_state` 维护 sticky floating（`src/tiling_core.rs:47-258`） | 在构造任何列/Stack/Deck 前排除 floating item |
| Deck geometry | `derive_column_geometry` 从信任的 slot 值派生 Stack/DeckFill、active completeness 与 projection chain；TooLarge item 是 invalid input（`src/deck.rs:155-273`） | 唯一 Deck 几何派生入口；没有 Deck-Oversized |
| Presentation | `ColumnPresentation` 已建模 selection、settlement、transaction、generation、frame/focus budget、late completion 与 PresentationOnly 闸门（`src/presentation.rs:1303-1360`, `:1696-1804`, `:1900-2330`） | 每列状态机；不要新写第二套状态机 |
| Deck input | `VerticalInputNormalizer`、`DeckSelectionPlan`、`DeckTargetRequest` 已实现（`src/deck_input.rs:155-245`, `:488-574`） | wheel/hotzone 归一化、selection 过滤、request_focus 位 |
| Display input routing | `ActiveDisplay` 和 `ActiveStrip` 都依赖 `Single<... With<ActiveDisplayMarker/ActiveWorkspaceMarker>>`（`src/ecs/params.rs:81-93`; `src/ecs/scroll.rs:31-43`） | 只能作为 single-active-display 输入边界；首版 Deck 不从 active strip 猜测其他 Display 的事件归属 |
| Focus | `FocusCoordinator` 已拥有 requested/confirmed/activation version、单次 native submission 和 250 ms/1 s/5 s readback（`src/ecs/focus.rs:321-370`, `:1044-1189`; `src/ecs/focus/activation.rs:9-135`） | Deck focus handoff 的唯一 native focus owner |
| Frame API | `WindowApi::{is_presenting,set_frame,update_frame}` 与 `ObservedWindowFrame` 已存在（`src/manager/windows.rs:162-231`, `:1388-1448`; `src/ecs.rs:501-508`） | Deck 精确 set-frame、AX readback、物理 frame 观察 |
| Mission Control | `MissionControlActive` 已是 Resource（`src/ecs.rs:689-691`）；scroll/hotzone 已在该状态关闭（`src/ecs/scroll.rs:45-61`, `src/ecs/mouse.rs:42-65`） | effect gate 的 overview 输入 |
| Query/Inspect/Bar | `spool space layout inspect` 已有 column/height/scroll row（`src/inspection/spool.rs:209-227`）；Bar 从 ECS snapshot 构建（`src/bar/state.rs:43-79`） | 追加 presentation 诊断字段与诊断标记 |

### 1.2 读写 API 的准确边界

当前没有名为 `TargetFrame` 的类型。可编辑 layout 的目标帧由 `Windows::target_frame()` 从 `DesiredWindowFrame`（优先）或 `Position`/`Bounds` 推导；`DesiredWindowFrame` 是 layout 的最终派生目标，`PresentedWindowFrame` 是唯一普通 commit 输入，`ObservedWindowFrame` 才是物理读回（`src/ecs/params.rs:523-564`; `src/ecs/window_frame.rs:17-35`）。`WindowManager` 是 session-level API Resource；单窗口 `set_frame/reposition/resize/focus/raise` 在 `WindowApi`，由 `Window` 组件持有（`src/manager/windows.rs:162-235`）。这里的“唯一 abstraction”不等于“安全 API”：当前 trait 的 `focus_with_raise`/`raise_without_focus` 仍是无 authority 的公开 native 方法（`src/manager/windows.rs:217-227`, `:1495-1517`），计划必须让它们只接受 gate 后的 opaque permit；Deck runtime 仍不得直接调用 AX/AppKit。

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
11. **`StripOffset` 没有 revision，且“唯一 writer”约定与当前代码不符。** 当前 `StripOffset` 是 `Clone + Copy + Deref + DerefMut` 的 public tuple 组件（`src/ecs.rs:488-499`）。`set_strip_offset` 声称是唯一 writer，却通过整组件 `try_insert` 写入（`src/ecs.rs:749-756`, `:790-795`）；`display_viewport_changed` 在 `src/ecs/layout.rs:653-672` 直接用 `.0` 读写，外部 resize adoption 在 `src/ecs/window_geometry.rs:585-601` 直接改 `.0.x`，strip spawn 也直接构造初值（`src/ecs.rs:861-866`）。生产 render 当前从同步维护的 `Position` 读取 offset（`src/ecs/layout.rs:2613-2616`; `src/ecs/render.rs:147-150`），不是让 `StripOffset` 自身成为 presented value。只在 `src/ecs.rs` 给字段加 private 仍不够：`layout.rs`/`window_geometry.rs` 是它的子模块，可以访问父模块 private 字段；即使字段私有，只要保留 `Clone`/`Copy`，也可 `let old = *offset; commands.entity(e).insert(old);` 把 revision 回退/重置。计划中的修复必须把类型移进独立私有实现模块、移除 `Clone/Copy/Deref/DerefMut`/整组件替换入口，只保留 spawn constructor 和原子 mutation API，并迁移全部 writer/reader；详见 §2.2。
12. **只在 `StackingPlan` 过滤还不够，普通 raise 仍有裸 Entity 旁路。** `TiledStacking::plan` 从整条 strip 生成 `bottom_to_top`（`src/ecs/focus/stacking.rs:66-81`），`raise_strip` 再对计划逐项执行（`:116-170`）；但 `RaiseWindow { with_strip: false }` 的 observer 直接调用 `raise_one(entity)`（`src/ecs/focus.rs:1191-1201`; `src/ecs/focus/stacking.rs:84-94`），而 `focus_entity(..., true)` 最终还可走 `focus_with_raise`（`src/ecs.rs:821-842`; `src/ecs/focus.rs:1170-1178`）。因此 candidate 过滤只能是一道闸，不能是唯一闸：计划、直接 raise、ordinary focus 和 floating raise 都必须消费同一个 ownership filter，且没有 bare `raise_one(Entity)` API；详见 §6.4。
13. **`Display::viewport` 会对不可表示输入静默回退。** `checked_viewport` 在 overflow、负 Dock 或非正尺寸时返回 `None`，但 `viewport` 会 `unwrap_or_else(safe_area)`（`src/manager/display.rs:187-241`）。Deck 若走后者，会在 Dock/padding 无法表示时继续用另一个矩形生成 frame，且 witness 看不出输入已被替换。所有 Deck viewport 采集必须使用 checked 路径并把 `None` 变成显式 Unknown/Blocked，见 §3.1/§6.3。
14. **多 Display 输入当前没有可执行归属。** scroll 直接取 `ActiveDisplay` 与 active strip，hotzone 虽按 point 找 Display，但最终仍只处理 active workspace（`src/ecs/scroll.rs:472-526`; `src/ecs/mouse.rs:75-123`）。在 per-Display router 存在前，Deck 只能按 §5.0 做明确限制，不能声称现有 `Single` 路径支持多 Display。
15. **lease 退出不会自动唤醒普通 Present/Commit。** `present_window_frames` 只处理 `With<WindowFrameMotion>`（`src/ecs/present.rs:144-157`），而普通 commit 由 `Changed<PresentedWindowFrame>` 或 marker 触发（`src/ecs/systems.rs:110-116`）。移除 `DeckWindowLease` 本身不满足这两个条件，必须显式插入 `DeckExitReconcile` 并唤醒 normal motion/commit；同时 `observe_external_window_geometry` 必须先更新 `ObservedWindowFrame`，只阻断 authored adoption/alignment/普通覆盖（`src/ecs/window_geometry.rs:215-283`）。
16. **纯 presentation 已有快速 stable，但缺少 probe-indexed final verification。** 当前匹配样例会立即写入 `stable_observation`，全部 member 有值就 `publish_stable_frames`（`src/presentation.rs:2017-2048`, `:2333-2401`），符合“首轮匹配后尽快 focus”的体验要求；但 runtime 仍需实现 probe index/generation fence，并让 1 s/最终 checkpoint 在 quick publish 后继续后台验证，不能完成新 generation。
17. **`WindowApi` 的直接 raise 仍是裸公共 native API。** `focus_with_raise`/`raise_without_focus` 在公开 trait 上无 permit（`src/manager/windows.rs:217-227`），实现也无 ownership gate（`:1495-1517`）；只在 ECS 调用点加 `DeckRaiseFilter` 不能阻止未来任何 caller 绕过。计划中的 API 必须改成消耗 opaque authority：普通 candidate 只能由普通 candidate ownership gate 签发，Deck permit 只能由 `DeckEffectExecutor` 签发；真正执行 AXRaise 的私有 helper 只被 trait impl 使用。这样无 permit 的 bare call 是编译错误，而不是靠 review 约定；详见 §6.4。

## 2. 目标架构：一个布局层，一个 presentation 层，一个 focus 层

```mermaid
flowchart LR
    A[NativeWindowSizeRange + WindowKey/incarnation/space] --> B[Tiling eligibility adapter]
    B -->|Eligible| C[Deck snapshot builder]
    B -->|TooLarge / Conflict / Unknown| X[Floating diagnosis; no column/Stack/Deck]
    L[LayoutStrip + ColumnState + HeightPolicy + eligible participants] --> C
    C --> D[Column width / Stack Flex / Deck geometry]
    D --> E[SpaceDeckRuntime per strip]
    I[configured input bindings] --> F[DeckPrevious / DeckNext commands]
    F --> E
    G[FocusCoordinator] --> E
    E -->|PresentationOnly FrameWrite| H[Deck frame executor]
    H -->|set_frame / update_frame| N[macOS Window API]
    N --> O[ObservedWindowFrame]
    O --> E
    E -->|quick-confirmed frames, request_focus| Q[existing FocusWindow trigger]
    Q --> G
```

### 2.1 状态所有者

| 状态 | 所有者 | 生命周期 |
| --- | --- | --- |
| authored layout/intent | strip 实体上的 `LayoutStrip` / `ColumnState` / `StackItemState` | 既有规则；Deck 只读 |
| 全局 strip 位置 | strip 实体上由 `src/ecs/strip_offset.rs` 私有实现的 opaque `StripOffset` 组件 | 构造入口只在 strip spawn；全部 writer 只经原子 `set_origin`；origin 与 revision 同步更新，Deck 只读同一快照并纳入 witness/ticket |
| 每个 Space 的 Deck 状态 | strip 实体上的 `DeckPresentationSet` | 与 strip 同生共死；detach 后保留，reparent/display 变化只失效 generation |
| 每列状态机 | `DeckPresentationSet.columns[ColumnId].presentation: ColumnPresentation` | 列存在期间保留 selection memory；列删除/split 后由新 `ColumnId` 建新项 |
| 每列已发布几何/滞回 | 同一 binding 的 `committed: Option<DeckCommittedGeometry>` | 只由稳定点更新；不写回 layout |
| input remainder | 同一 `(binding, column)` 的 `normalizer: Option<VerticalInputNormalizer>` | 只服务当前 Deck 模式；离开 Deck/列丢失/pointer target/快捷键 release/display reconnect 时清空 |
| generation witness | 同一 binding 的 `witness` | 保存 viewport、display、structure、participant、incarnation、constraint revision 与 `StripOffsetWitness`；不等则失效 |
| Deck 写入票据 | 每个受控 window 上的 `DeckWindowLease` / `DeckWriteTicket` | 与当前 column/generation 绑定；Blocked 时保留 lease 以冻结新效果，不写回退 frame |
| 全局 confirmed focus | 现有 `FocusCoordinator` Resource | 不复制；Deck 只读 snapshot |
| Mission Control / display topology | 现有 `MissionControlActive` / `NativeTopology` Resource | effect eligibility 输入，不成为列状态 |
| `DeckRuntimeMode` | 单一 Resource（由配置构造） | `Off|Diagnostic|Enabled`；默认 `Enabled`，详见 §8 |
| 本 tick 的 snapshot batch / effect queue / hit-test result | system-local `Local` | 只活一次 system run，不能保存 generation、timer、selection 或 last stable；跨 tick 的东西必须回到上面的 component/resource |
| AxisFit / geometry / projection chain | 纯值 | 来自已信任输入，不持有 ECS/native 状态，也不直接产生 effect |

建议的数据形状（proposed，不是 HEAD 已存在）：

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
  structure_revision, current_width_revision, height_revision,
  eligibility_revision, participant_set_hash, mode_input_hash,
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

// src/ecs.rs
mod strip_offset;                       // implementation module; representation is not visible here
pub(crate) use strip_offset::StripOffset;

// Read-only surface used by layout/render/deck readers:
//   origin() -> Origin
//   revision() -> u64
// Atomic mutation used by every writer:
//   set_origin(next: Origin) -> Result<StripOffsetChange>
// No public constructor, Default, Deref/DerefMut, or field accessor.
// spawn_layout_strip delegates to a module-internal constructor with revision = 0.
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

唯一例外是 `StripOffset` revision：它属于整条 strip，改变时会同时使该 strip 上**所有** Deck 列的 generation 失效。计划中的类型闸门不是“把字段写成 private 然后继续放在 `src/ecs.rs`”：Rust 子模块可访问父模块 private 字段，`layout.rs`/`window_geometry.rs` 仍能绕过方法。修复必须采用独立私有实现模块：

```rust
// src/ecs.rs
mod strip_offset;
pub(crate) use strip_offset::StripOffset;

// src/ecs/strip_offset.rs
#[derive(Component, Debug)]          // intentionally no Clone/Copy/Deref/DerefMut
pub(crate) struct StripOffset {
    origin: Origin,                  // private to this module
    revision: u64,                   // private to this module
}
```

`StripOffset` 的 representation（`origin`、`revision`）只在该模块内可见；模块外只能 query 组件并调用：

- `origin() -> Origin`、`revision() -> u64`、`snapshot() -> StripOffsetWitness`，供所有 reader 使用；
- 原子 `set_origin(next) -> Result<StripOffsetChange>`：先比较 origin，相同则 `Unchanged` 且不 bump；不同则先 `checked_add(1)`，成功后才同时写入 origin/revision，返回 `Changed { previous, revision }`；overflow 不修改任何字段并返回 invariant error；
- 模块内部 constructor 只由 `spawn_layout_strip` 的 spawn helper 调用，固定 `revision = 0`。没有 `new`、`Default`、`Clone`、`Copy`、Deref/DerefMut、public field、struct literal、`From`/conversion 或整组件 replace 入口；
- `StripOffsetWitness { origin, revision }` 是允许复制/跨线程传递的只读 snapshot；它不能反向构造组件、修改 world，也不能作为旧的 revision 再插回实体。

`SpawnCommandsExt::set_strip_offset` 必须排队一个 mutation command 去调用 `set_origin`，不能再用 `try_insert(StripOffset(origin))` 替换组件；该 command 保留现有 `RepositionMarker` 调度语义并在 mutation error 时记录 invariant 错误。任何用整组件替换的写法都会把 revision 重置为 0，等同 ticket 回滚漏洞。除 spawn helper 外，禁止 `Commands::{insert,try_insert,remove,take,replace}`、`EntityWorldMut`/`World` 的同名路径、`EntityCloner`/scene/Node clone 或任何 toolkit copy 把 `StripOffset` 复制、移出、降级为普通元组再插回；生产代码只允许持有 `Mut<StripOffset>` 后原地调用 `set_origin`。若第三方 toolkit/API 必须克隆一批实体，显式 exclude `StripOffset`，并在目标 strip 上重新从 spawn constructor 建立 rev 0（或按已接受的迁移语义重新初始化），不能把源实体的旧组件搬过去。

计划迁移的全部生产 writer：

1. `SpawnCommandsExt::set_strip_offset`（`src/ecs.rs:749-756`, `:790-795`）：保留唯一 command 入口，改为 mutation command；scroll、autocenter、layout clamp、`ensure_visible` 等既有 caller 不改语义。
2. `display_viewport_changed`（`src/ecs/layout.rs:603-681`）：translation/first-observation 两处直接赋值（`:659-660`, `:671-672`）先算完整 `next_offset`，每 strip 每轮最多调用一次 `set_origin`；必须先用 `origin()` 读取。
3. 外部 resize adoption（`src/ecs/window_geometry.rs:552-601`）：把 `:600` 的分轴写法改为完整 `Origin::new(next_x, origin.y)` 后调用一次 `set_origin`；`:586`/`:589` 的读取改用 `origin()`。
4. strip 初始化（`src/ecs.rs:861-866`）：只经私有模块的 spawn constructor 创建 `revision = 0`。现有 direct fixture constructor（`src/ecs/scroll.rs:897`; `src/tests/interaction.rs:3209,3683`; `src/tests/layout_strip.rs:390,454`）必须先 spawn strip 再调用 `set_strip_offset`，不得 `insert(StripOffset(..))` 或 struct literal；对应 `.0` 读取也迁到 getter。
5. 现有 reader 同步迁移到 `origin()`/`revision()`，包括 `src/ecs/scroll.rs:234,237,616`、`src/ecs/focus.rs:824,827`、`src/ecs/layout.rs:2186,2206,2209,2281`、`src/ecs/native_space.rs:737,740` 以及相关测试；presented `Position` 仍由原路径单独维护，不能把它当作 retained offset 的第二个可写真源。

验收必须同时有编译期与源码级证据，以下测试文件与 API 均为 proposed：

- `src/tests/strip_offset_guard.rs` + `tests/ui/strip_offset_*`（新增 `trybuild` dev-dependency，或等价的 rustc compile-fail harness）：编译失败必须覆盖 `*offset`（move out non-`Copy`）、`StripOffset { origin, revision }`、`offset.clone()`/`StripOffset::clone(&offset)`、`commands.entity(e).insert(old_offset)`、`insert(old_offset.clone())`，以及 `let x = *offset; ...` 后的旧组件重插。private module 外的 sibling 对字段访问也必须编译失败；整个 crate 内不存在任意 Entity constructor，也没有 `DerefMut`。
- source-level guard 扫描除 `src/ecs/strip_offset.rs` 外的 `src/ecs/**.rs`、相关 tests 与 toolkit glue，按调用语义拒绝 `StripOffset(`/`StripOffset {`、`.origin =`/`.revision =`、`Query<&mut StripOffset>` 之外的 mutation route，以及 `insert`/`try_insert`/`remove`/`take`/`replace`/`clone_entity`/`EntityCloner`/`Node` clone 中携带该组件的路径。不能只 grep 字段名：guard 必须证明组件实例没有被 move out/移出实体/复制后重插，也扫描 `Deref`/`Index`/`as_ref` 等看起来不像字段名的替换写法。
- runtime revision-reset regression：spawn 后 revision 为 0；每个生产 writer 的 changed 写入只 +1、同值写入不 bump、overflow 保持 origin/revision 不变；任意允许 writer 序列都不得把 revision 降回 0。
- ABA/旧组件：`A(rev 0) -> B(rev 1) -> A(rev 2)`；rev 0 与 rev 1 的 ticket 在最终 checkpoint 都不能认可新的 A。即使测试把 `StripOffsetWitness` 复制成 `old_snapshot`，也不能用它在 world 中重建旧组件；乱序晚到的 B/旧 checkpoint 只能更新 observation/诊断。
- rollback/cancel：取消 generation、lease exit 或 frame retry 失败都不得把 offset 回滚成旧值或清零 revision；只有用户/布局的新合法 `set_origin` 能产生下一 revision。
- `ColumnWitness` 的 origin/revision 必须来自同一次 `snapshot()`/同一次读取，readback ticket 同时携带二者；首版只做“整 strip 失效并重新投影”。

offset 批处理顺序必须固定且可重放：一个 strip reducer 先按 column ordinal、再按 `ColumnId` 排序所有受影响列；先对所有列发 `ReplaceGeneration(StripOffsetChanged)` 并取消旧 ticket/focus completion，再统一记录新 `StripOffsetWitness`；等完整 250 ms 后按同一顺序建立候选和发写。每个旧 generation 的最后 stable native frame 只保留为诊断/最后已知物理状态，不能发布成新 target 的 `StablePresentation`；同一 window 若因错误列归属出现两次，整批进入 invariant error 而不是任选一列。

只重置“稳定计时”，不使当前 frame transaction 失效的输入：同 generation 的 write/retry、`ObservedWindowFrame` 的短暂 motion/抖动、focus submission 的进度、以及**其他列**的 focus 改变。其他列 focus 只更新全局 `FocusedActive`，不能重置本列 250 ms（ADR 0023 `:328-329`, `:363-369`）。

`Witness` 的变化必须由一个 reducer 在一次批处理里合并。若当前 transaction 在 `Applying/AwaitingFrame/AwaitingFocus`，先发 `PresentationEvent::ReplaceGeneration(cause)`；下一稳定点再 `begin_target`。如果只是 constraint unknown，按 §1.3 的新 pending-state API 原地停在 Pending，不递增 generation。

## 3. 数据流：从 LayoutStrip 到 native frame 和 focus

### 3.1 输入 snapshot

每帧的 Deck snapshot builder 读取以下 ECS/native 输入，但不修改布局：

1. strip：`Entity + LayoutStrip + NativeSpace + ChildOf(Display) + StripOffset + VisibleNativeSpaceMarker/ActiveWorkspaceMarker`。`NativeSpace.id` 与 `strip.id()` 必须相等；不相等时本 Space 只进入诊断错误，不生成 target。`origin`/`revision` 只能通过同一 `StripOffset` 读取的 `origin()`/`revision()` 组成一个 `StripOffsetWitness`；它们不能来自两次查询或一个可替换的组件。由于当前类型还不是这个 private-module API，`src/ecs.rs:488-499`, `:790-795` 只描述迁移前事实；计划中的类型边界和全部 writer 见 §2.2。Space/strip 事实见 `src/ecs/native_space.rs:36-59`, `src/ecs/layout.rs:893-925`。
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

### 3.2 资格、几何与列宽派生

对每个 Display/Space：

1. 先用 `Display::checked_viewport` 的完整 usable viewport 做 item 资格判定，不能使用当前列宽/高或 `stack_content_height` 代替。每个 item 先逐 native member/tab、逐轴检查已 checked 的 `min > viewport`；任一 member 命中即 TooLarge，直接建立 `FloatingTooLarge` 并排除出列/Stack/Deck，即使同轴 sibling Unknown。这个 short-circuit 必须先于会返回 Unknown 的跨成员 merge；当前代码尚未实现，见 §4.2。
2. 新窗口没有可信 size 时只处于 `PendingSize`/临时浮动；Unknown 与 KnownUnbounded 严格区分。已知一轴 TooLarge 时即使另一轴 Unknown 仍可定 TooLarge；无已知超大但任一轴 Unknown 时不猜 unbounded。`min > max` 是 Conflict，不是 TooLarge。
3. 对每个列，只收集当前 `TilingEligible` 的 items。宽区间使用 `lower=max(item min)`，有限 max 全存在时 `upper=max(item max)`，任一 `KnownUnbounded` 时把 pre-cap upper 设为 viewport width，最后 `upper=min(upper, viewport_width)`；`actual=clamp(current_actual, lower, upper)`。没有隐藏旧 width intent，宽度受限到 600 后约束放宽也不自动恢复 900。Unknown/Conflict/Unrepresentable 不产生猜测宽度。
4. 构造 `ColumnGeometryInput` 时，`ColumnViewport.strip_width` 是完整可用 viewport width，`slot_width`/height 是该列当前可用范围；items 保持 Stack 顺序；active item 是本列 remembered selection。然后调用唯一 `derive_column_geometry`（`src/deck.rs:162-226`）。
5. 普通 Stack 采用 Flex：按 HeightPolicy/weights 填满整列；某 item 达到 native max 后把剩余空间分配给仍可增长项；全组都到 max 仍有剩余时保持从上到下连续排列，空白留底部，不做整组垂直居中。
6. content height `== viewport` 仍为 Stack；仅严格 `>` 且所有 item 各自 fit 时进入 Deck。Deck 每项请求 viewport height，受 max 限制时取 max；width 与 height 各自在可用区域小于时居中、等于时铺满。旧“所有 item 共用 top-left”不再适用。
7. 纯 geometry 输出局部 slot rectangles。写入前用同一 `StripOffsetWitness` 和 `DisplayViewportWitness` 转成 native target；不能在生成候选后重新读取实时 offset/viewport。
8. 状态映射：
   - `Derived` → 只读 snapshot；稳定后可成为 presentation candidate。
   - 资格层 `PendingSize/ConstraintsUnknown` → 仅记录当前浮动/诊断；不创建列成员、不产生 frame/focus。已 Tiled 后的临时 Unknown 保留 Tiled 和最后 confirmed state，不重写 membership。
   - 已 Tiled 后确认 TooLarge/Conflict → 移除 Stack membership 转浮动；原列正常 reflow，不留 ghost slot。焦点窗口被迫浮动时焦点继续跟随实际窗口，selection fallback 不抢 focus。
   - `Pending(NativeEvidenceUnknown)`、`Blocked(ConstraintConflict/Unrepresentable)` → 保留最后 stable layout，不猜宽度/高度；viewport 不可表示时连 geometry 都不构造。
   - `InvalidInput(IneligibleItem)` → 视为资格 adapter 错误，记录诊断并停止本列新 effect；不能把 TooLarge 再送入 Deck derivation。

### 3.3 选择、target 和写入

1. `ColumnSelection` 由本列 remembered selection、confirmed focus visit、DeckStep 或 fallback 更新；非焦点列的 DeckStep 可以单独走到 Settled，不等待全局 focus（ADR 0023 `:460-464`）。
2. 将纯 snapshot 转成 `PresentationCandidate`。candidate 的 frame `members` 覆盖**该列所有 Deck item 的当前可呈现 surfaces**，而 `focus_target` 只指向 active item 的代表 surface。原因：Deck 要让所有 item 落在同一 viewport region 并各自居中，不能让 inactive item 留在旧 Stack 坐标；native tab 的 inactive member 仍参与 constraint merge，但不作为独立 frame write，只有当前 presenting surface 可写（`src/manager/windows.rs:162-179`, `:1243-1245`）。
3. 目标进入 `ColumnPresentation::begin_target`；若列只有 selection 变化，仍建立 `PresentationOnly` 新 generation。250 ms quiet 后产生 `ReadyToApply`，`issue_frame_writes` 生成每个 member 的 `FrameWrite`（`src/presentation.rs:1696-1748`）。
4. Deck 专用 executor 只消费 `FrameWrite`，不消费 layout renderer 的普通 target。每个 write 附一个 `DeckWriteTicket`，校验 strip、column、item、`NativeMemberKey`、incarnation、当前 NativeSpace、同一快照取得的 `StripOffsetWitness`、`DisplayViewportWitness.revision/input`、`is_presenting()`、当前 availability、没有 reassign/fullscreen/visibility 冲突。当前 viewport 不是 `Known` 或 revision 不同，ticket 直接 stale；不得重新调用 fallback `Display::viewport` 补帧。
5. 写 frame 成功后，只报告 `FrameWriteResult::Applied`；AX 暂时错误报告新的 `Uncertain`；只有 definitive AX refusal 报告 `Refused`。`WindowApi::set_frame` 的返回值不是 stable success evidence；后续 250 ms/1 s/5 s readback 仍必须执行（ADR 0023 `:425-433`, `:437-458`）。具体稳定语义见 §6.3。
6. 同一 generation 下，**第一次**所有相关 member 都匹配 target 的 probe-indexed sample 即可发布 quick `StablePresentation` 并允许一次 focus/raise；1 s/最终 checkpoint 不是快速发布和 focus 的前置条件，而是在后台继续验证已发布 generation。最终 checkpoint 失败不隐藏、不突然回滚、不自动重试，保留最后可用 frame 与 confirmed focus。若任一 member identity 不再匹配，或 ticket 的 `StripOffsetWitness`/viewport revision 已过期，旧 ticket/readback 只能是 observation，不能完成新 generation（`src/presentation.rs:1976-2064`, `:2333-2402`）。现有 pure first-match 代码已满足快速发布部分；probe-indexed runtime API 与 final background verification 仍是 planned。
7. 当 quick `stable` 已发布且 `request_focus=true`，才产生一次 `FocusSubmission`；`DeckEffectExecutor` 先签发绑定 generation/member 的 `DeckRaisePermit`，再以 private typed ingress 发 `FocusWindow { raise: Deck(permit), ... }`。ordinary `focus_entity` 不能携带该 authority，也不能被 Deck executor 用来绕过 gate；只有 `FocusCoordinator` 的 confirmed focus 精确匹配 item/surface/incarnation 时，pure transaction 才进入 Settled（`src/ecs/focus.rs:684-734`, `:899-989`, `:1044-1189`）。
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
5. **Planned short-circuit：** 在调用会因任一 Unknown 直接返回 Unknown 的跨成员 merge 之前，逐 member、逐轴检查已 checked 的 `min > Display viewport`。任一 member 已确认超大时直接保留该已知 TooLarge 轴，即使同轴 sibling Unknown；局部 Conflict/Unrepresentable 先判定，局部超大后再 merge 剩余证据。当前 `merge_axis_evidence` 还没有这项 API，不能把现状当成满足最终规则。
6. 对其余证据调 `merge_axis_evidence`：任一 Unknown/Unusable => Unknown；所有 unbounded => KnownUnbounded；有 bounded 则 `min=max(mins,1)`, `max=min(maxes)`；不饱和。
7. 资格合格后，把各 item 的 merged width evidence 交给 `resolve_column_width`；不要把 Unknown 合并成 unbounded，也不要从 observed frame 反推列宽。item height evidence 留在 `DeckItemInput.vertical_evidence`。

注意现有 `sync_stack_height_constraints` 的 `saturating_add` 和 `None` 语义（`src/ecs/layout.rs:431-489`; `src/ecs/height_intent.rs:149-162`）只能继续服务当前 Stack/authored path，不能被 Deck 约束采纳器复用。

### 4.3 失败分类

| 输入事实 | 映射 |
| --- | --- |
| 新窗口没有可信 size；或没有已知超大但至少一轴 Unknown | `PendingSize`/临时浮动 + `FloatingReason::ConstraintsUnknown`；不创建 tiled membership、不产生 frame |
| 任一 member 的 checked min > Display viewport 对应轴，即使同轴 sibling Unknown 或另一轴 Unknown | 最终规则为 `FloatingTooLarge { horizontal, vertical }`；已知超大轴即可证明，直接浮动并排除出列/Stack/Deck。当前 merge 会先把 known+Unknown 合成 Unknown，因此必须由 Slice A 的 pre-merge short-circuit 实现；现状仍是代码缺口 |
| 已 Tiled 后证据暂时 Unknown | 保持 Tiled 与最后 confirmed state；暂停依赖未知证据的新 effect，不自动踢出 |
| 已 Tiled 后确认 TooLarge/Conflict | 移除 Stack membership、转浮动并 reflow；原焦点窗口继续持有焦点，fallback 不抢 |
| TooLarge 后恢复 Eligible | `FloatingFitRecovered`；“可平铺但仍浮动”，只有 explicit retile 才尝试，成功默认作为新列 |
| bounded interval `min > max` | `ConstraintConflict`；保留冲突原因，不当作 TooLarge |
| padding/负值/checked arithmetic/final i32 conversion 失败 | `Unrepresentable`；不猜 frame，保留最后稳定布局 |
| Display viewport 不可表示 | `Blocked(DisplayViewportUnrepresentable)`；不调用 `safe_area` 回退，不产生 Derived/target/frame |
| 无 eligible focus/switch target | transaction `Failed(TargetUnavailable)`，settlement 仍 Pending，不清 stable/confirmed focus |
| geometry input 结构错误 | 内部 invariant error：不新写 frame，保存 last stable；TooLarge 应在资格层被排除，不能走到这里冒充 Conflict |
| write 暂时无 readback 或 motion | `Pending(FrameInFlight)`，同 generation readback/retry |
| final checkpoint stable mismatch / definitive refusal / budget exhausted | 保留 last usable frame 与 confirmed focus，记录 `PresentationUnconfirmed/Refused`；不隐藏、不突然回滚、不自动 retry，`PresentationOnly` 不 alignment/adoption |

## 5. 输入接入

### 5.0 首版多 Display 限制（明确不支持）

首版不实现跨 Display 的 Deck input router。当前 `ActiveDisplay` 同时依赖唯一的 `ActiveDisplayMarker` Display 和唯一的 `ActiveWorkspaceMarker` strip（`src/ecs/params.rs:81-93`），`scroll_strip` 又直接使用这组 `Single` 参数决定 viewport、offset 和目标 strip（`src/ecs/scroll.rs:472-526`）。因此现有代码只回答“当前 active display 是什么”，不能回答“某个 pointer/scroll/hotzone 属于哪个 Display 的哪个 Space”；本方案不把这两件事混为一谈。

第一版的强制边界：

1. Deck input 分支先找到包含当前 pointer 的 `Display`。hotzone 自带 point，已有 point→Display→active workspace 模式（`src/ecs/mouse.rs:75-99`）；但 `Scroll/Swipe/TouchpadDown` 事件本身没有 point（`src/events.rs:267-279`），所以新增一个只记录 pointer 的 `DeckInputRouteCache { point, display_entity, topology_revision }`：由 pointer-carrying `MouseMoved/MouseDown/MouseDragged/HotzoneClick` 更新，由 scroll/hotzone 系统只读；它不是第二个垂直 delta reader。cache 缺失、Display topology/`ActiveDisplayMarker` 改变、或 point 无法归属时，本帧丢弃 Deck branch，不能回退到 active strip 猜测。WindowApi/native cursor API 若后续接入，也必须经主线程 wrapper，不能让该 cache 成为第二套 native FFI。
2. 只有该 Display 带 `ActiveDisplayMarker`，其 active strip 带 `ActiveWorkspaceMarker`，并且两者是父子关系时，才允许 Deck selection/normalizer 更新。point 命中非 active Display、Display 归属不明或 strip 归属不明时，Deck branch 产生“unsupported_multi_display”诊断并消费/丢弃该 DeckStep；不得把 delta 送到另一个 Display 的 strip。
3. effect gate 也使用同一条件：非 active Display 上不创建/延续 Deck lease，不 set-frame、不 raise、不 focus；`Diagnostic` 可以只读显示 snapshot，但 `Enabled` 的 native effect 为零。
4. `ActiveDisplayMarker` 改变时，旧 Display 上已有 Deck lease 进入 §3.4 的显式 exit reconcile，旧 generation 失效并取消 readback completion；新 active Display 从自己的 strip 重新等 250 ms，不迁移任何 presentation/normalizer/generation。
5. `src/ecs/params.rs` 的 `Single` 保持不动，作为首版限制证据；`src/ecs/deck_runtime.rs` 保存 `DeckInputRouteCache`，`src/ecs/scroll.rs` 加 Display/active-strip 归属 gate，`src/ecs/mouse.rs` 更新 point cache 并加同样的 active-display gate。`src/ecs/focus.rs` 的 autocenter 仍按 focused entity 的 Deck ownership gate；`src/ecs/focus/stacking.rs` 则按每个 candidate entity 的 lease/presentation ownership 过滤，不能复用 autocenter 的 focused-column 判断。真正支持多 Display 需要把 cache 提升为 per-display `DeckInputRoute`/query，并补 scroll/hotzone/focus/stacking 的 per-display 测试；列入后续 slice，不在 Slice B 假装完成。

### 5.1 命令绑定、wheel 与阈值

`scroll_strip` 仍是同一 frame 内唯一读取 `InputEvent::Scroll/Swipe/TouchpadDown` 的系统（`src/ecs/scroll.rs:305-341`, `:472-623`）。不要新增第二个 `MessageReader`。把输入适配拆成两层：

1. **配置/绑定层**把原始 roll、hotzone 或其他用户输入映射到离散 `DeckPrevious`/`DeckNext` 命令。修饰键+滚动只是 suggested default binding，不是 Deck 内建规则；未配置绑定时普通滚动不切换 Deck、不抢焦点。全局默认 threshold 与 per-binding override（override 替换该 binding 的默认值）都必须是 finite 且 `> 0`，现有 `VerticalInputConfig::new` 只提供单 binding 的校验基础（`src/deck_input.rs:65-118`）。产品 runtime 固定 no-wrap/`Clamp`；`Wrap` 仅是纯 planner API 的非产品测试能力，配置层不得暴露。
2. **Deck command 层**按目标列（当前焦点列或 pointer 命中列）执行命令。只有 `Deck` presentation 的 eligible items 参与；Stack mode 继续既有 `scroll_column_under_cursor` 和 `ColumnState.scroll_offset_y`。
3. 连续滚动累计达到 threshold 时最多发出一个命令，并保留低于安全余量的 remainder；一次大 delta 不得跨过多个 item。方向反转、移动列、切换 pointer target 或松开快捷键都清空累计；释放后的惯性不得继续触发。
4. normalizer 生命周期绑定 `(display, strip, ColumnId, committed mode, binding)`：进入/离开 Deck、列重建、display reconnect、ActiveDisplay 改变、overview 开始或 transaction Blocked 时清空。不能用全局 accumulator 串列。
5. 当前列 transaction 不是 Selecting/Settled 时命令被丢弃，不排队；Mission Control、非 Deck、无 eligible、首尾固定 clamp 同样 no-op。产品路径不得传 `Wrap`；`DeckRuntimeMode::Off` 不安装 command branch，`Diagnostic` 只记录计划，不产生 native effect。

**验收必须覆盖**：未绑定垂直 roll 无 Deck selection/focus；自定义全局/per-binding threshold；finite>0 校验；一阈值最多一命令；方向反转/移动列/快捷键 release 清空；惯性不续命令；pointer-target 成功后置前并取得焦点；transaction active/overview/边界 no-op 不排队；Stack offset 前后不变；非 active Display 零 Deck effect。

### 5.2 已移除的 hotzone（历史记录）

本节方案已由 [ADR 0025](../adr/0025-visible-sliver-parking.md) 完全移除，不再实现。
保留以下文字只为解释当时的设计基线；现行方案是 visible sliver + native click。

`hotzone_click_trigger`（`src/ecs/mouse.rs:69-125`）保持水平导航和 Stack 垂直导航。它已经按 point 找到 Display/active workspace，但还要增加 §5.0 的 `ActiveDisplayMarker` 检查；只有 active Display 上 pointer 命中的 Deck 列才把 Top/Bottom click 映射到同一个 `DeckPrevious`/`DeckNext` 命令：

- Top → `DeckPrevious`，Bottom → `DeckNext`；
- Left/Right 继续原 `left_neighbour/right_neighbour` 列导航；
- 每个 click 最多一个命令；产品固定首尾 clamp/no wrap；transaction active/overview/非 Deck 时 no-op，不排队；
- 不把 pointer entry 当 click：当前输入只有 `HotzoneClick`（`src/events.rs:273-274`, `src/platform/input.rs:332-345`），首版不承诺 “enter 自动重复”。

### 5.3 command target 与焦点

- 当前焦点列作为 target 时，如果它是 Deck，`DeckPrevious/Next` 更新本地 selection；切换成功后保留该列焦点。
- pointer 命中列作为 target 时，命令成功后该列置前并取得焦点；这是已确认的用户选择。pointer 归属不明或落在非 active Display 时丢弃命令，不能用 geometry 最近邻或 active strip 猜测。
- Stack 列的 pointer 命令不进入 Deck planner；按既有 Stack/scroll 行为处理，不能因普通滚动隐含 focus。
- Focus handoff 只能走现有 `FocusCoordinator`，不得直接写 `FocusedMarker` 或把 requested focus 当成 confirmed。focus submission 必须等所有相关 member 的 quick frame confirmation 完成。
- transaction active/Mission Control/无 eligible/边界 no-op 不排队；背景列不能因 unrelated focus 改变而等待或重新发布 active。

## 6. 效果顺序、authority 和失败保持

### 6.1 真实顺序

```text
input command / confirmed focus / layout+constraint change
  -> 新 witness（含 StripOffset/Display viewport revision；必要时 invalidate generation）
  -> eligibility + selecting + 250 ms quiet
  -> Applying (PresentationOnly)
  -> frame write per presentable member
  -> first same-generation, probe-indexed confirmation that every member position matches
       -> publish quick stable frame
       -> request_focus=false -> Settled
       -> request_focus=true  -> exactly one existing FocusWindow submission
       -> confirmed focus matches item/surface/incarnation -> FocusedActive
  -> background 1 s / final checkpoint continues verification
       -> success: retain stable + focus
       -> mismatch: retain last usable frame + confirmed focus, record Blocked(Failed), no hide/rollback/retry
```

Mission Control 的权威闸门放在 **Deck transaction scheduler**：overview 开始时当前 Deck generation 记为 `Failed(Deferred)`，已发出的 native call 只观察、不 retry；结束/恢复后新建 generation 并重新等 250 ms。不能依赖普通 `commit_window_frames` 的 `postponed` 分支，因为该分支仍允许普通 write（`src/ecs/systems.rs:1215-1219`）。

关键点：

- 250 ms settle 前只能更新 pure selection/geometry candidate；不能发出 frame、raise、focus 或 alter `LayoutStrip`。
- frame 写入后第一次确认所有相关 member 位置正确，就应发布 quick stable、置前/焦点；不能被 5 s final checkpoint 阻塞。
- 后续 final checkpoint 失败不隐藏、不突然回滚、不自动 retry；保留最后可用画面与 confirmed focus，记录诊断并等待用户操作或新 generation。
- quick confirmation 与 final checkpoint 都必须携带 generation、probe index、write generation、surface/incarnation 与同一 `StripOffsetWitness`/`DisplayViewportWitness`。late old readback 不能完成新 generation。
- `WindowApi::focus_with_raise` 只发 native focus/raise，不是 focus 成功证据；confirmed focus 仍由 FocusCoordinator observation 决定。
- 所有 frame/readback failure 都不得改 authored intent，不得 adoption/alignment。

### 6.2 authority 传播

- 每个 Deck `FrameWrite` 的 authority 固定为 `IntentAuthority::PresentationOnly { presentation_generation }`；retry/readback 只能 `FrameWrite::retry` 继承同一 authority（`src/presentation.rs:1204-1242`）。
- Deck executor 的 API 不接收 `AuthorizedEdit`/field binding，也不调用 `sync.bind_frame_intent`、`RealizationAlignments.record`、`LayoutStrip::set_width_intent`、`set_height_policy`、`set_height_weight_for_alignment` 或 external adoption。
- 新增 `DeckWindowLease` 只阻断普通 authored adoption/alignment 和普通 frame 覆盖；`window_geometry::observe_external_window_geometry` 仍必须运行并更新 `ObservedWindowFrame`（`src/ecs/window_geometry.rs:215-283`）。Deck 期间的 observation 只记录事实，不能直接形成 authored edit；退出时用 `DeckExitReconcile` 的 `observation_floor` 和 quiet/revision gate 隔离旧 readback，详见 §3.4。
- 最终 mismatch 即使显示了一个稳定 frame，也只能进入 `FinalMismatch` 诊断并 `Blocked(PresentationUnconfirmed)`；如果 authority 不是 authored，`IntentAuthority` 类型上没有 alignment gate，runtime 也必须没有 fallback 分支。
- 首次实现测试必须覆盖“Deck write 失败后 authored intent revision/weight 不变，`RealizationAlignments` 无新记录，`adopt_*` 未被调用”。

### 6.3 readback、quick confirmation 与 retry

- Deck executor 使用完整 `set_frame(target)`；`set_frame` 返回 frame 只作为本 attempt 的 readback/diagnostic，不单独证明 stable。
- 每次 write 建立 `DeckWriteTicket { generation, member, write_generation, target, strip_offset, display_viewport_revision, probe_index, next_probe }`。ticket 必须绑定 write generation 和 probe index。
- 按 `PresentationBudget::frame_readback_offsets`（250 ms、1 s、5 s）读回。第一次同一 generation 下所有相关 member 位置正确的 sample 可以发布 quick stable 并触发一次 focus；相同 tick 的失败不能先按 quick 成功、又用 late/old sample 完成新 generation。
- quick publish 后仍保留后台 verification schedule。1 s/最终 checkpoint 只确认已发布 generation，不重复 raise/focus；它们不得在 quick publish 前作为阻塞焦点等待。
- Display viewport 的失败是 generation 输入变化，不是 frame mismatch。`checked_viewport` 返回 `None` 时先 stale 未完成 ticket/focus completion，取消 pending frame/focus intent，进入 `Blocked(DisplayViewportUnrepresentable)`；恢复后再建新 generation。
- retry 只允许同 generation、同 authority、同 strip offset/viewport revision 的 bounded attempt。最终 checkpoint mismatch/definitive refusal/budget exhausted 后不隐藏、不突然回滚、不自动重试；保留 last usable frame + confirmed focus，进入诊断 Blocked/Failed，等待新的用户操作或新 generation。
- 旧 generation、旧 probe、旧 strip offset/viewport revision 的完成只能更新 observation/diagnostic，不能发布 stable、raise 或 focus。
- 重试、读回、失败保持均不得进入 alignment/adoption，也不得写 WidthIntent/HeightPolicy/weights/membership。

### 6.4 Focus side-effect 与 z-order ownership

Deck transaction 期间的普通 focus/z-order side effect 不能“确认后再说”或全局关闭；必须按 item/candidate 精确 gate。只在纯 `StackingPlan` 的 `bottom_to_top` 中过滤仍不充分：除了计划构造与 ECS caller，真正执行 raise 的 `WindowApi` 自己仍是裸公共 API。当前至少有这些绕过层次：`RaiseWindow { with_strip: false }` observer 直接调用 `TiledStacking::raise_one(entity)`（`src/ecs/focus.rs:1191-1201`; `src/ecs/focus/stacking.rs:84-94`），floating 切换也发出同一事件（`src/commands.rs:786-804`）；ordinary `focus_entity(..., true)` 则可能在 activation 中执行 `focus_with_raise`（`src/ecs.rs:821-842`; `src/ecs/focus.rs:1170-1178`）。计划中的修复引入共享的 `src/ecs/deck_raise.rs`：

```text
DeckRaiseFilter::classify(entity) -> DeckOwned | Ordinary(OrdinaryRaiseCandidate)
DeckRaiseFilter::authorize_deck(proof: DeckStableProof, expected_generation) -> Result<DeckRaisePermit>

OrdinaryRaiseCandidate  // opaque; private fields, constructible only by DeckRaiseFilter
DeckStableProof         // opaque; only DeckEffectExecutor can construct after first probe-indexed confirmation
DeckRaisePermit         // opaque; only DeckRaiseFilter::authorize_deck can construct from proof
```

- `is_deck_owned` 的解析顺序固定为 entity -> containing `LayoutStrip`/`StackItemId` -> `DeckPresentationSet`，并直接检查 live `DeckWindowLease`。当前 selected representative、dormant native tab、任一 native member 都归到同一个 `StackItemId` 的 Deck ownership；不能用“当前窗口没有 lease”或 `FocusedMarker` 所在列来判断。
- `StackingPlan.bottom_to_top` 改为 `Vec<OrdinaryRaiseCandidate>`：`bottom_to_top` 生成每个 entity 后立即调用同一个 `DeckRaiseFilter`，Deck-owned candidate 在纯值阶段变成 suppression diagnostic，不进入计划；`raise_strip` 只消费已签名 candidate。
- `TiledStacking::raise_one` 的签名改为只接收 `OrdinaryRaiseCandidate`，不提供 `raise_one(Entity)` 或等价 bare wrapper。调用 native `raise_without_focus` 前仍需 revalidate ownership；candidate 在排队期间变为 Deck-owned 时静默 zero-raise。
- `RaiseWindow { with_strip: true }` 走上述计划；`with_strip: false` 先经 `DeckRaiseFilter::classify(entity)`，只有 `Ordinary` token 能调用 `raise_one`。因此焦点在 Stack、Deck、floating，或 strip 混合 Stack + Deck 列时，Deck-owned item 的直接 raise 都是零；非 Deck Stack/float 行为不变。
- `focus_entity`/`restore_focus_entity` 仍可请求 focus，但 `FocusWindow` 的内部 `bool raise` 改成 typed ingress `RaiseIntent::{FocusOnly, OrdinaryRequested, Deck(DeckRaisePermit)}`；trigger 构造方不能预先伪造 ordinary token。admission 将 `OrdinaryRequested` 经 filter 转成 stored `RaiseAuthority::{NotRequested, Ordinary(OrdinaryRaiseCandidate), Deck(DeckRaisePermit), SuppressedDeckOwned}`；目标是 Deck-owned 时只能是 `SuppressedDeckOwned`。到 native submission 再做一次 ownership/identity revalidation，防止请求在等待期间变成 Deck-owned。
- `focus_without_raise` 当前只有在已有 focused window/app 时才可调用；activation 不能用“`!raise` 但没有 focused context”的 `else` 分支回退到 `focus_with_raise`（`src/ecs/focus.rs:1170-1178`）。`SuppressedDeckOwned` 只能在安全 focus-only 前置条件存在时调用 `focus_without_raise`，否则保持 unsubmitted/Blocked(`NoRaiseSafeFocusPath`)，raise 计数仍为 0。`NotRequested` 的非 Deck 路径保留现有行为；任何 authority 在 native call 前发现 target 已变 Deck-owned 都转成 `SuppressedDeckOwned`。最终只有两种 authority 可以进入 `focus_with_raise`：revalidate 成功且在 native call 时仍非 Deck-owned 的 `Ordinary`（用于普通 Stack/float），或 `DeckRaiseFilter::authorize_deck` 批准并精确匹配 target/generation 的 `Deck` permit（只用于 Deck item）；Deck-owned target 永远不能由 ordinary authority raise。
- `DeckEffectExecutor` 是唯一能构造 `DeckStableProof` 并取得 `DeckRaisePermit` 的路径。proof 绑定 `strip + item + member WindowKey/incarnation/surface + presentation_generation + probe_index + StripOffsetWitness`，且只有在同一 generation 的所有相关 member 已由首次 quick confirmation 确认、`request_focus=true`、当前 lease/ownership 仍匹配时才可构造；后台 1 s/final checkpoint 只确认已发布 generation，不延迟首次 focus，也不重复 raise/focus。`DeckRaiseFilter::authorize_deck` 再校验 expected generation 并 mint permit。stale/mismatched permit 只记诊断并 zero-raise。不得直接调用 `WindowApi::focus_with_raise`。
- `autocenter_window_on_focus` 在被聚焦 entity 属于 `DeckFocusOwnership` 时仍在入口 return，不写 `StripOffset`。这与 raise gate 独立，不能因为 focus-only raise 被降级就重新允许 autocenter。
- 普通 `FocusCoordinator` 仍是 native focus admission/confirmed/activation 的唯一 coordinator；Deck executor 只拥有“何时、对哪个 Deck generation 发请求”的 intent ownership，不复制 readback 状态机。Deck z-order 只由 `DeckZOrderPlan` 表达，不创建 Deck-wide order-out。

验收必须覆盖：普通 direct `RaiseWindow { with_strip: false }` 对 Deck-owned item 为 0；混合列且焦点在普通 Stack 列时 Deck candidate 仍为 0；`focus_entity(deck_item, true)` 降级为 focus-only 且 raise 为 0；焦点在 floating 时同 gate；native tab 的 selected/dormant/multi-member 无旁路；普通 Stack/float 的既有 raise 顺序/次数不退化；`DeckEffectExecutor` 是唯一能让 Deck item 收到一次 raise 的路径，stale permit 为 0。

### 6.5 Native raise authority（proposed API，尚未实现）

当前 `WindowApi` 由 `Window` 直接 `DerefMut` 到 trait object（`src/manager/windows.rs:162-235`），所以只在 `focus.rs`/`stacking.rs` 加 filter 不能封住未来 caller。计划把 trait 改成下列 capability-shaped surface；这些类型和签名都是 proposed，不是 HEAD 已实现：

```text
// src/ecs/deck_raise.rs: constructors are private to this module
OrdinaryRaiseCandidate { target_window_key, target_incarnation, classified_origin, /* private */ }
DeckRaiseFilter::classify(entity) -> DeckOwned | Ordinary(OrdinaryRaiseCandidate)

// src/ecs/deck_runtime.rs: only DeckEffectExecutor can construct this proof
DeckStableProof { strip, item, member, generation, strip_offset, /* private */ }
DeckRaiseFilter::authorize_deck(proof, expected_generation) -> Result<DeckRaisePermit>

// src/manager/windows.rs: consumes authority; no bare overload
FocusRaisePermit = Ordinary(OrdinaryRaiseCandidate) | Deck(DeckRaisePermit)
WindowApi::focus_with_raise(psn, permit: FocusRaisePermit)
WindowApi::raise_without_focus(permit: OrdinaryRaiseCandidate)
WindowApi::focus_without_raise(...)       // does not raise; keeps existing behavior
```

- `OrdinaryRaiseCandidate`、`DeckStableProof`、`DeckRaisePermit`、`FocusRaisePermit` 都不得实现 `Clone`/`Copy`、`Default`、`From` 或其它可伪造构造；没有 public fields/variants constructor。`OrdinaryRaiseCandidate` 只能由 `DeckRaiseFilter::classify` 在检查 entity -> strip/item -> live `DeckWindowLease`/ownership 后创建；Deck 项只能得到 `DeckOwned`，ordinary caller 永远拿不到 token。`DeckStableProof` 只能由 `DeckEffectExecutor` 在首次 quick confirmation 通过且 generation/lease/identity 全匹配后创建；后台 final checkpoint 只验证已发布 generation，`DeckRaisePermit` 只能由 `DeckRaiseFilter::authorize_deck` 消耗该 proof 后创建。
- `WindowApi::focus_with_raise` 与 `raise_without_focus` 必须按值消费 permit；token 绑定目标 `WindowKey + incarnation + surface`（Deck token 还绑定 strip/item/generation/`StripOffsetWitness`），trait impl 在真正 AXRaise 前校验 token target 与 `self` 一致，不匹配就诊断并 zero-raise。这样同一个 token 不能跨窗口/跨 generation 重放，也不能“排到队列后再换目标”。
- `focus_with_raise` 只接受 `FocusRaisePermit` 的两种合法 authority；`raise_without_focus` 只接受 ordinary candidate。真正的 AX/cg 调用收进 `manager/windows.rs` 私有 helper（例如 `focus_with_raise_checked`/`raise_without_focus_checked` 只接受已校验 token），FFI helper 不出模块。`focus_without_raise` 由于不改变 z-order，可以保留无 permit，但仍只能走已有的 safe focus-only 前置条件。
- 普通 non-Deck 路径必须保留合法 wrapper，不能全局降级：StackingPlan/direct `RaiseWindow { with_strip:false }`/floating 用 filter 签发的 `OrdinaryRaiseCandidate`；ordinary `focus_entity(..., true)`、focus restore、fullscreen/space handover 的既有 focus 请求用 `FocusRaisePermit::Ordinary`。凡 candidate 在 native submission 前被 revalidate 为 Deck-owned、incarnation 变化或 lease 新建，都只记 suppression，zero-raise。Deck-owned item 只能得到 `FocusRaisePermit::Deck` 且只能走一次；`DeckRaiseFilter::authorize_deck` 失败时不得退回 ordinary。
- source guard/trybuild：无 permit 的 `window.focus_with_raise(psn)`、`window.raise_without_focus()` 必须编译失败；扫描全仓，`kAXRaiseAction`/`AXUIElementPerformAction` 只允许出现在 `src/manager/windows.rs` 的私有 helper，`focus_with_raise`/`raise_without_focus` 调用点只允许是持有 permit 的 wrapper；不得出现 `focus_with_raise_checked`/`raise_without_focus_checked` 的直接 caller。
- 正路径测试至少各一组 ordinary 与 Deck：ordinary Stack/floating/fullscreen focus 的 raise 次数与 baseline 一致；Deck valid permit 恰好一次，stale/wrong target/wrong generation/queued ownership change 为 0。真正 Deck-owned item 的 ordinary `focus_with_raise`/`raise_without_focus` 均为 0。

## 7. 观测、诊断和 Bar

### 7.1 第一阶段诊断字段

`spool space layout inspect --source spool --show presentation`（名称可落在 `Resource::SpaceLayout` 的 valid path）至少输出：

- Space：`space_id`, `display_id`, `display_active`, `visible`, `viewport_state`（`known`/`unknown`/`unrepresentable`）, `viewport`, `display_viewport_revision`, `topology_generation`, `strip_offset`, `strip_offset_revision`, `runtime_mode`, `effect_eligibility`, `input_scope`（首版为 `active_display_only`）。
- Column：`column_id`, ordinal/kind, `layout_participants`, `constraint_participants`, `focus_switch_participants`, `mode_raw`, `mode_committed`, `mode_hysteresis`, `summary`, `active`, `selection`, `selection_reason`, `focused_active`, `focus_owner`（`ordinary`/`deck`）。
- Transaction：`generation`, `settlement`, `reason`, `transaction`, `quiet_since_ms`, `write_attempts`, `next_probe`, `stable_policy`（`quick_probe_match_with_background_final_check`）, `last_stable_native`, `blocked_since_ms`, `authority`（始终 `presentation_only`）。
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
- `deck_focus_side_effect_gate`：autocenter suppressed 记 focused entity/列；`DeckRaiseFilter` 对 StackingPlan、direct `with_strip=false`、floating、ordinary focus 分别记录 candidate entity/item/authority/原因。混合 Deck + Stack 中即使焦点在普通 Stack 列，Deck-owned candidate 也必须留下 suppression 记录；非 Deck candidate 不能被误标为 suppressed，Deck executor valid permit 也不能被记成普通抑制；
- `deck_native_raise_permit`：permit kind（ordinary/Deck）、target `WindowKey+incarnation+surface`、generation、strip/item、是否 revalidate 成功、是否被 consume；无 permit/伪造/permit target mismatch 只能 zero-raise；
- `deck_blocked`：reason、last stable frame、last confirmed focus、whether any later retry is allowed。

复杂 snapshot/reconcile systems加 `#[instrument(level = Level::DEBUG, skip_all, fields(space_id, display_id, column_id, generation))]`；不要把 full frame 或 pointer 坐标在高频 INFO 里打印。

### 7.3 Bar

第一阶段不改变真实窗口行为时，Bar 只增加**诊断标记**：

- `BarColumn` 增加 `presentation: Option<BarDeckStatus>`，字段为 raw/committed mode、active completeness、settlement、focused-active；由 `BarStateParams::project_windows` 从 `DeckPresentationSet` 查询。
- `DeckRuntimeMode::Diagnostic` 时在 column 图标后用 `D`（Deck settled）、`D*`（pending）或 `!`（blocked）表示；`Off` 不画任何新增标记，现有布局/封装/菜单带不变。
- `DeckRuntimeMode::Enabled` 是否长期显示标记，建议默认只在 diagnostic/开发构建显示；生产是否保留由协调者决定（见 §11）。Bar 不读取 Deck 的 write ticket，也不触发 focus。

## 8. 分阶段实施 slices

所有阶段保持 `DeckRuntimeMode` 的 `Off | Diagnostic | Enabled` 三态；产品默认 `Enabled`，显式 `Off` 保留旧行为，`Diagnostic` 只读，只有 `Enabled` 且 effect gate Ready 才写 native。阶段不得合并成一次大提交。

### Slice A：tiling eligibility、floating adapter 与只读 geometry

**目的：** 证明完整 viewport 资格、sticky floating、列宽/Stack Flex/Deck geometry 和 diagnostics 能在真实 ECS snapshot 上稳定派生，但不改变现有布局或 native 行为。

**范围：** `src/ecs/deck_runtime.rs`、`src/ecs/strip_offset.rs`（proposed）、`src/ecs.rs`、`src/presentation.rs`、`src/inspection/spool.rs`、`src/bar/{model,state,runtime}.rs`、相关 tests。纯规则直接复用 `src/tiling_core.rs:20-358`、`src/axis_fit.rs:177-263`、`src/deck.rs:162-410`；另需新增 per-member confirmed-overflow short-circuit，位于 `merge_axis_evidence` 会产生 Unknown 之前。

**验收：**
- [ ] 每个 item 在跨成员 merge 前逐 member 检查；同轴 known-too-large + sibling Unknown → TooLarge；另一轴 Unknown 不改变已知 TooLarge；若无任何已知超大才因 Unknown pending；`min>max` 为 Conflict；Unknown 与 KnownUnbounded 严格区分。当前 merge 尚未满足 known+Unknown 案例，short-circuit 是本 slice 的 planned 代码任务。
- [ ] 新窗口无 trusted size 不进入 Stack；Eligible 自动 Tiled；TooLarge/Conflict sticky floating；Tiled 后临时 Unknown 仍 Tiled；确认 TooLarge/Conflict 后移除 Stack membership、无 ghost slot，其他窗口正常 reflow。
- [ ] 焦点窗口被迫浮动后焦点仍在该窗口；selection fallback 不抢 focus。恢复 Eligible 只进入 `FloatingFitRecovered`，explicit retile 成功默认新列，失败保留原因与实际窗口。
- [ ] 只从 eligible items 计算列宽；lower=max mins；upper=max finite max 或 viewport（任一 KnownUnbounded）后 cap viewport；actual=clamp(current)，旧 900 不因 600 约束放宽而恢复；full width=upper；Unknown/Conflict/Unrepresentable 不产生猜测 target。
- [ ] Stack Flex 从上到下填满、max 后剩余重分配、全到 max 时空白在底部；不做整组垂直居中。
- [ ] content==viewport 仍 Stack；严格 > 才 Deck；所有 Deck item 请求 viewport/max，width/height 独立居中；没有 Deck-Oversized、screenshot/minimize/order-out。
- [ ] `StripOffset` 私有 origin/revision witness、generation invalidation、compile-fail/source guard 与现有 writer 迁移仍按原计划；`Display::checked_viewport` 不可用时没有 Derived/target/frame。
- [ ] `Off/Diagnostic` Mock write/raise/focus counters 为 0；诊断输出 floating reason、eligibility、column width/projection、settlement 和 pending/floating transition。

### Slice B：离散 Deck command input（无 native effect）

**目的：** 把配置绑定与 Deck 输入生命周期接入，但只更新 presentation selection/diagnostic。

**范围：** `src/deck_input.rs`、`src/ecs/deck_runtime.rs`、`src/ecs/scroll.rs`、`src/ecs/mouse.rs`、`src/config.rs`、interaction/runtime tests。

**验收：**
- [ ] Deck 只暴露 `DeckPrevious`/`DeckNext`；wheel/hotzone 只是绑定来源，未配置修饰键滚动不切换 Deck、不抢焦点。
- [ ] 全局默认 threshold + per-binding override 可配置且 finite>0；达到阈值最多一个命令，安全余量低于 threshold，一次大 delta 不跨多个 item。
- [ ] 方向反转、移动列、pointer target 改变、快捷键松开清空累计；释放后的惯性不续命令。
- [ ] Top/Bottom click 调同一 previous/next；Left/Right 保留列导航；pointer-target 命令成功后列置前/取得焦点，focused-column target 保持焦点。
- [ ] transaction active/Mission Control/非 Deck/无 eligible/首尾 no-op 不排队；Stack wheel 仍写原 `scroll_offset_y`，Deck 不写它。
- [ ] active Display 以外、point 归属不明、多 Display cross-route 均为零 Deck command/selection，且不借用 active strip 猜测。
- [ ] 本 slice 的 `FocusWindow`、`set_frame`、`reposition`、`resize`、raise counters 全为 0。

### Slice C：Deck frame write/readback（无 raise/focus）

**目的：** 用 `PresentationOnly` transaction 真实写 Deck frames，验证 quick confirmation 与 final checkpoint，而不改 authored intent。

**范围：** `src/ecs/deck_runtime.rs`、`src/presentation.rs`、`src/ecs/view/window_frame*.rs`、`src/ecs/{systems,present,window_geometry}.rs`、`src/ecs/deck_raise.rs`（proposed）、tests。

**验收：**
- [ ] Deck write 完整使用 `set_frame`，ticket 绑定 generation/write/probe/member/surface/incarnation、strip offset revision 与 Display viewport revision。
- [ ] 所有相关 member 第一次同 generation probe-indexed 位置匹配即 quick stable；1 s/final checkpoint 继续后台验证；quick focus 不等待 5 s。
- [ ] final mismatch/refusal/budget exhausted 保留最后可用画面与 confirmed focus，不隐藏、不突然回滚、不自动 retry；等待用户操作或新 generation。
- [ ] late old generation/probe/strip offset/viewport completion 只更新 observation/diagnostic，不能发布 stable/raise/focus。
- [ ] Deck failure 后 authored WidthIntent/HeightPolicy/weights/membership revision 不变，`RealizationAlignments` 无新记录，adoption 调用为 0。
- [ ] Display viewport Unknown/Unrepresentable 时不产生 frame；恢复后重新 settle。
- [ ] Mock request order、retry counters、quick vs final timelines、Stack baseline 回归全绿。

### Slice D：raise/focus transaction 与 pointer-target 置前

**目的：** 在所有相关 frame quick-confirm 后，以单一 FocusCoordinator/Deck executor 路径置前和确认焦点。

**范围：** `src/ecs/deck_runtime.rs`、`src/ecs/deck_raise.rs`、`src/ecs/focus.rs`、`src/ecs/focus/stacking.rs`、`src/manager/windows.rs`、focus/raise tests。

**验收：**
- [ ] pointer-target Deck 命令成功后列置前并取得焦点；focused-column 命令保持该列焦点；背景列无请求时不抢 focus。
- [ ] 只有 quick frame confirmation 完成后才发一次 focus/raise；final checkpoint 后不重复 focus。
- [ ] 所有 ordinary raise 入口共享 `DeckRaiseFilter`；Deck-owned item 的 ordinary/direct/floating/focus-only raise 均为 0，只有 executor exact generation permit 可 raise。
- [ ] stale/wrong generation/wrong member/wrong surface permit zero-effect；无 permit native raise API 编译失败。
- [ ] FocusCoordinator confirmed focus 是唯一成功证据；requested、AX 返回或 raise 返回都不算 confirmed。
- [ ] 普通 Stack/float/fullscreen 的 raise 次数和顺序不回归；authored intent 仍 unchanged。

### Slice E：真机验收与默认启用

**目的：** 在真实 macOS 桌面验证全部风险，再单独决定默认 `Enabled`。

**必须记录：**
- [ ] 完整 Display viewport 扣菜单栏/Dock；任一轴太大多 member/native tab 直接浮动；sticky TooLarge、Conflict、Unknown、FitRecovered、explicit retile 成功/失败与焦点保持。
- [ ] Stack Flex、max Slack、底部空白、Deck content==viewport、严格 > 才 Deck、width/height 独立居中和全宽 upper。
- [ ] 未绑定普通滚动 no-op、自定义阈值、方向反转、move/release/inertia、hotzone same command、pointer-target 置前/focus。
- [ ] 250 ms settle + quick focus ≤1 s 体验；1 s/final checkpoint 失败仍保持 last usable frame/focus，无 hide/rollback/retry。
- [ ] 透明/半透明、Mission Control/Exposé、AX tree/VoiceOver/app switcher、z-order/hit-test、native tabs、user-minimized/hidden/fullscreen。
- [ ] 多 Display/Space 换入换出只对 ActiveDisplay visible active Space 产生 effect；TooLarge 按窗口所属 Display 判定且 sticky；其他 Display 零 Deck effect。
- [ ] `cargo test -p spool`、`cargo clippy -p spool --all-targets -- -D warnings`、source/compile-fail guards 与 inspection JSON/截图/日志证据齐全。
- [ ] `Off` 可即时关闭；默认启用可配置回退。任何 native raise bypass、旧 generation stable、viewport fallback frame、offset revision reset 或 authored intent 改动均判定失败并保持显式 Off。

**回滚：** mode fallback 到 `Off`；不写回旧 geometry、不补 component clone/setter、不恢复无 permit raise、不迁移 launchd。真机验收前本文与 ADR 0024 继续标注“未实现、未真机验收”。

## 9. 与现有实现的冲突与保留/替换决策

| 冲突点 | 当前事实 | 决策 |
| --- | --- | --- |
| tiling eligibility | 现有纯 `classify_tiling_eligibility`/`observe_tiling_state` 未被 ECS runtime 调用（`src/tiling_core.rs:154-258`; `src/main.rs:44`）；现有 merge 遇 sibling Unknown 会丢失同轴 known-overflow | 先做 pre-merge per-member overflow short-circuit 与 eligibility/floating adapter；TooLarge item 不进入列/Stack/Deck |
| column width | 纯 `resolve_column_width` 已按 current clamp 与 full_width=upper（`src/tiling_core.rs:261-336`） | runtime 只喂 eligible items；删除隐藏旧 width intent，full-width 不无条件 100% |
| Deck mode | 纯 geometry 只有 Stack/DeckFill；TooLarge 输入是 invalid input（`src/deck.rs:26-33`, `:228-273`） | 保留 Stack/DeckFill；删除 Deck-Oversized，不恢复旧 top-left 规则 |
| ADR 0022 column scroll | `scroll_strip` 写 Stack offset（`src/ecs/scroll.rs:343-457`, `:512-623`） | Stack 路径保留；Deck command 不写 offset；未绑定滚动不切 Deck |
| ADR 0017 strip offset | 当前 tuple/无 revision 且 writer 多处 | 迁移到私有 origin/revision witness；Deck 不写 offset，任一变化整 strip generation invalidation |
| ordinary/direct raise | 多条裸 raise 入口与无 permit native API | 所有 ordinary 入口共享 ownership filter；Deck 只接受 executor permit；无 permit 编译失败 |
| Display viewport | `Display::viewport` 可静默 fallback `safe_area()` | Deck 只消费 checked viewport；Unknown/Unrepresentable 不产生 frame |
| hotzone/focus | Top/Bottom 是 vertical neighbour + explicit focus | Deck 改为同一 previous/next command；pointer target 成功后置前/焦点，Stack 原路径保留 |
| quick stable | 纯 presentation first matching 后立即 publish（`src/presentation.rs:2017-2048`, `:2333-2401`），已满足快速发布部分 | 保留 first-match quick focus；新增 probe-indexed API 与后台 1 s/final checkpoint；final 失败不隐藏/回滚/自动重试 |
| authored authority | 普通 commit 可 alignment；Deck 必须 presentation-only | Deck readback/retry/final failure 不 adoption/alignment、不改 membership/weights/height/width intent |

## 10. 风险、真机门槛与首版不承诺事项

| 风险 | 设计边界 | 证据要求 |
| --- | --- | --- |
| strict viewport TooLarge | 任一 member 的 checked min > 整块 Display viewport 直接浮动；sibling Unknown 不掩盖；不扩列/不造滚动/不裁切 | short-circuit 尚未实现；需要 multi-member/native tab 真机 |
| sticky floating / retile | TooLarge 后变大屏不自动回 tiling；FitRecovered 保持浮动，显式 retile 默认新列 | 需要换 Display/Space/viewport 和显式命令真机 |
| column width / Flex | current actual 唯一目标；full_width=upper；max 后 Slack；不做整组垂直居中 | 需要不同 app native max/min 真机 |
| Deck display | 每项 viewport/max，width/height 独立居中；透明窗口可能露出其他表面 | 不能承诺只显示一个视觉面；AX/z-order 仍需真机 |
| command input | 未绑定普通滚动 no-op；阈值/惯性/释放由 binding layer 控制 | 需要真实 trackpad/wheel 和配置真机 |
| quick/final check | first matching 快速 focus；final failure 保持 last usable，不隐藏/rollback/retry | 需要慢应用/拒绝/动画/Mission Control 真机 |
| multi-display | 首版只 ActiveDisplay visible active Space；其他 Display 零 effect | 完整路由是后续 slice，不承诺多 Display |
| crash/restart | 不由本文定义持久化改写的窗口状态；不以 screenshot/minimize/order-out 隐藏 | 真机 risk 需单独记录，不能改 authored intent 掩盖 |

首版不承诺：多 Display 完整 Deck routing、透明窗口只显示一个视觉面、AX tree 只暴露 active item、z-order/hit-test 完美、隐藏 Space 的 native write、Panel/Bar 长期 badge 呈现、任何 screenshot/minimize/order-out 替代。

## 11. 默认策略与已解决/未来产品问题

### 11.1 实现默认（proposed）

- **模式默认：** 产品默认 `Enabled`；`Diagnostic` 手动只读；显式 `Off` 仍提供旧 Stack 行为。
- **Deck 进入/退出：** 进入严格 `content_height > viewport` 且所有 item 各自 fit；`==` 保持 Stack。是否设置 presentation hysteresis 只能作为一项性能/体验优化，不能把 TooLarge item 改回 Deck；退出必须按 eligibility 和最新 content 重新评估。
- **Frame/focus：** 250 ms settle；quick frame confirmation 立刻 focus；后台 1 s/final checkpoint 仅验证；focus submission 后仍使用现有 250 ms/1 s/5 s confirmed-focus probes。
- **输入：** 只接受配置层发出的 `DeckPrevious/DeckNext`；修饰键+滚动是建议默认，不是内建规则。
- **Display：** 只 ActiveDisplay visible active Space；其他 Display 不产生 Deck effect。
- **Strip offset：** Deck 不写；进入保留 Stack offset，退出按新 content/viewport 重新 clamp。
- **Viewport：** fail closed 到 Unknown/Unrepresentable；不允许 `safe_area` fallback 后继续 frame。

### 11.2 本次已解决（不再是 open questions）

- TooLarge 的判定域是完整 Display viewport，不是列槽；multi-member 任一成员超大即整项超大。
- TooLarge/Conflict/Unknown 的浮动原因和 sticky 生命周期已确定。
- current actual width 是唯一目标；full-width=upper，max-width 居中；Unknown/Conflict 不猜宽度。
- Stack 使用从上到下 Flex，Deck 只接合法 content overflow，且 width/height 独立居中、没有 Deck-Oversized。
- Deck 只暴露 previous/next；raw input 由配置绑定；threshold 可配置，产品固定 no-wrap/`Clamp`，pointer-target 成功后置前/焦点。
- quick frame confirmation（同 generation 第一次所有相关 member 匹配）后立即允许一次 focus/raise；final checkpoint 在后台继续验证，失败保留最后可用画面/focus，不隐藏/回滚/retry。
- 首版 Deck 只处理 ActiveDisplay 的 visible active Space。

### 11.3 仍需未来产品/发布决定（不阻塞本文规则）

- Bar 在 `Enabled` 模式是否长期显示 Deck/floating badge；本文只定义诊断数据和未来 UI 需要展示的原因。
- 真机通过后是否切换默认 `Enabled`，以及发布节奏。
- hidden/inactive Space 是否允许未来 native write 预执行；当前仍沿用既有可见性保护，不在本轮放宽。
- 完整多 Display Deck routing 与 per-display command/generation API，另立 slice 和 ADR/研究。

## 12. 交付与验证清单

本文只改文档。提交前执行：

- [ ] `cargo fmt --all --check`
- [ ] `cargo test -p spool`
- [ ] `cargo clippy -p spool --all-targets -- -D warnings`
- [ ] `git diff --check`
- [ ] 不启动 daemon、不修改 launchd、不触碰真实窗口；真机验收属于 Slice E，继续标“未实现、未真机验收”。
- [ ] commit 后 `git status --short` 为空。

实现约束仍包括：AppKit/CoreGraphics 主线程、`WindowApi`/manager seam、不得 `cargo clean`、不得假设源码热替换 daemon、launchd migration/install 未授权、Mock/CI 不得触碰真实窗口。

## 13. 参考

- [ADR 0024](../adr/0024-tiling-eligibility-floating-and-deck-commands.md), [ADR 0023](../adr/0023-axis-fit-and-stack-deck-presentation.md), [ADR 0022](../adr/0022-columns-are-vertically-scrollable-content-surfaces.md), [ADR 0017](../adr/0017-the-strip-is-a-scrollable-surface.md), [ADR 0013](../adr/0013-space-handover-only-native-identity.md), [ADR 0016](../adr/0016-native-fullscreen-is-a-window-fact.md)
- [Architecture](../ARCHITECTURE.md), [AGENTS.md](../../AGENTS.md)
- `src/tiling_core.rs`, `src/axis_fit.rs`, `src/presentation.rs`, `src/deck.rs`, `src/deck_input.rs`, `src/main.rs`
- `src/ecs/layout.rs`, `src/ecs/height_intent.rs`, `src/ecs/window_frame.rs`, `src/ecs/scroll.rs`, `src/ecs/mouse.rs`, `src/ecs/focus.rs`, `src/ecs/focus/stacking.rs`, `src/ecs/present.rs`, `src/ecs/window_geometry.rs`, `src/ecs/params.rs`, `src/ecs/systems.rs`, `src/ecs/reconcile.rs`
- proposed: `src/ecs/strip_offset.rs`, `src/ecs/deck_runtime.rs`, `src/ecs/deck_raise.rs`
