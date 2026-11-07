# 让 native tab 对上层透明：封装设计

> **Historical record — superseded policy (2026-09-20).**
> [ADR 0013](../adr/0013-space-handover-only-native-identity.md) now requires
> Space handover as the only cross-surface identity evidence. Anchor identity
> and geometric/publication replacement are removed, not retained as fallback.
> Implementation/acceptance claims below describe earlier versions; consult the
> current architecture and subsequent verification rather than treating them
> as current guarantees.


设计日期：2026-09-19。状态：**提案，未实施**。前置证据见
[space-handover-signal-2026-09-19.md](space-handover-signal-2026-09-19.md)（1325/1326 实测）
与 [other-macos-wms-native-tabs-2026-09-19.md](other-macos-wms-native-tabs-2026-09-19.md)（跨工具对照）。

## 目标

操作者的要求原句：

> 我希望 tab 窗口和普通窗口对上层保持透明。就像管理普通窗口一样。

当前**不透明**。实测泄漏（`grep represented_window_id\|retained_identity` 在 `src/ecs/` 命中 **13** 处，
另有两处结构性泄漏）：

| 位置 | 泄漏的 tab 概念 |
| --- | --- |
| `triggers.rs:1424` `retained_identity_match` | 「按 chrome 对象匹配同一扇窗」整段推理 |
| `triggers.rs:1432` | `previous.retained_identity() == Some(identity)` |
| `triggers.rs:1441` `replacement_source` | 「新 surface 是否接替旧实体」 |
| `triggers.rs:1471,1486,1547` | `represented_window_id` / `retained_identity` 混合判据 |
| `triggers.rs:1507` `bootstrap_replacement` | 几何 bootstrap（实测永不成立） |
| `triggers.rs:1601,1692` | 「提交前先调一次把 chrome 抓住」（缓存预热） |
| `reconcile.rs:1316` | 跟踪「控制目标换到了哪个 id」 |
| `reconcile.rs:1373` | 缓存预热 + 观察者重注册 |
| `systems.rs:1699` | 提交前问「我是不是显示中的那个 tab」 |
| `focus/stacking.rs:93` | `raise_one` 用同一判据 |
| `focus/stacking.rs:232` | 识别「tab 变了不是焦点变了」 |
| **`systems.rs:1727`** | `strip.is_inactive_tab(entity)` 显式分支 |
| **`layout.rs:1595`** `is_inactive_tab` | **native** tab 概念，却长在 `LayoutStrip` 上（注释原文：*"Native tabs retain individual identities but only the selected member represents the physical window"*） |
| `LayoutStrip` | `Column::Tabs` / `StackItem::Tabs`（legacy 存储，被上面那条借用） |

同时 `WinID` 被上层当作**身份键**（`state.rs:105` `HashMap<WinID, Entity>`、
`focus.rs` 多处 `window_id: WinID`），而 tab 切换正是让这个键变化的操作。

**张力**：上层想要「一扇窗一个稳定身份」，OS 给的是「一个 tab 一个会变的 surface 身份」。

## 关键洞察：透明不等于消灭 WinID，而是让 WinID 只做「当下寻址」

透明性不能靠「假装 id 不变」实现 —— id 就是变了。透明的定义是：

> **上层永远不需要知道「这个窗口有 tab」这件事。** 它只知道「一个布局实体，
> 当前由某个 native surface 代表」。换 surface 是平台层的事，与布局、焦点、
> 导航、Bar、脚本无关。

`represented_window_id` 这个**名字本身就是泄漏**：它把「代表关系」暴露给了上层。
上层真正需要的问题只有两个：

1. **「这个实体现在是不是它自己呈现出来的那个？」** —— 用于：能否写几何、能否 raise。
   现在写成 `represented_window_id() == id()`，泄漏了「另有一个代表 id」。
   应改写为**布尔问题**：`is_presenting()`。
2. **「这个实体当前的原生目标是谁？」** —— 用于：把 AX 观察、焦点复核、几何写入
   指到当下正确的元素。这**不该由上层问**，应由平台层在实体内部解析。

## 设计：把「代表关系」变成平台层的私有事实

### 已存在的接缝

`WindowApi` trait（`src/manager/windows.rs:167`）就是平台层与上层的接缝。
它已经有正确的形状：上层持有 `Window`（`Box<dyn WindowApi>`）组件，所有平台
操作都过这个 trait，mock 也在这一层替换。**复杂性不需要新接缝，只需要收回泄漏。**

### 接口改动

```rust
// 新增：上层唯一需要的「呈现」问题，布尔语义
/// Whether this entity is currently presenting its own outlet, so a geometry
/// write or a raise reaches the window the entity stands for. A native tab
/// that is not the selected one is not presenting: the application owns those
/// surfaces, and writing to one would move a surface the user cannot see.
fn is_presenting(&self) -> bool;

// 移除：上层不再需要，也不应知道「代表」这个概念
- fn represented_window_id(&self) -> Result<WinID>;
- fn retained_identity(&self) -> Option<WindowIncarnation>;
```

`is_presenting()` 的实现收进平台层，就是现在那两处的合取：

```rust
fn is_presenting(&self) -> bool {
    self.represented_window_id().is_ok_and(|target| target == self.id)
}
```

**深度**：接口从「返回一个 id，调用者自己比较」变成「回答一个是非题」。
调用者不再需要知道代表关系存在，也不需要持有「自己的 id」来比较。

### 调用点的改写

| 位置 | 现在 | 之后 |
| --- | --- | --- |
| `systems.rs:1699` | `match represented_window_id() { Ok(id) => id == window.id(), Err(..) => warn + false }` | `window.is_presenting()`；错误诊断移入平台层（它才是知道原因的人） |
| `stacking.rs:93` | `represented_window_id().is_ok_and(\|id\| id == window.id())` | `window.is_presenting()` |
| `stacking.rs:232` | `pid 相同 && represented_window_id() == untracked_id` | 见下「未追踪焦点」 |
| `reconcile.rs:1316` | 收集 `(entity, target)` 然后重绑定 | **整段移入平台层**（见下） |
| `reconcile.rs:1373` | `let _ = candidate.represented_window_id();`（预热缓存） | 由平台层在构造时自行预热 |
| `triggers.rs:1601,1692` | 同上，预热 | 同上 |
| `systems.rs:1727` + `layout.rs:1595` | `strip.is_inactive_tab(entity)` | **布局层不再需要**：`is_presenting()` 已表达同一件事，且不需要布局知道 tab 存在 |

### `reconcile.rs:1316` 是真正的收益点

`refresh_window_representations` 现在做了三件事，全在 ECS 层：

1. 找出「代表 id ≠ 自己 id」的实体（**tab 概念**）；
2. 校验目标唯一、inventory 唯一、audit 通过、无其他实体占该 id（**平台/账目概念**）；
3. 换掉组件、重注册观察者、`swap_remove` 候选、失效缓存、插纠正帧。

第 1 步是纯 tab 概念泄漏。第 2、3 步是平台细节。**整段应下沉为平台层的一个操作**：

```rust
/// Adopt the application's current native target for this entity, if it has
/// moved to another surface. Reports whether anything changed.
///
/// The application may present the same logical window through a different
/// native surface at any time — a native tab change, a reparented chrome
/// object, a rebuilt tab bar. Which surface currently stands for the entity
/// is this layer's business; callers only ever see one window.
fn reattach(&mut self) -> Result<bool>;
```

调用方（reconcile）只剩一句：`if window.reattach()? { /* 帧纠正 */ }`。
**判据、唯一性校验、观察者重注册、缓存失效全部消失**。

### 「未追踪焦点」（`stacking.rs:232`）的改写

这段的意图是：「焦点报了一个未追踪 id，但那个 id 其实是**已追踪实体的新 surface**，
不是真的新窗口，所以别当作焦点变化」。改成平台问句：

```rust
/// Whether `id` is a surface this entity is currently presenting.
/// Used to recognise the application re-presenting an already tracked window.
fn is_presenting_surface(&self, id: WinID) -> bool;
```

`is_presenting()` 即 `is_presenting_surface(self.id())`。一个问句，两个用途。

### `bootstrap_replacement` 的归宿

`triggers.rs:1507` 的几何 bootstrap（要求「旧 surface 已从屏上撤出 + 同矩形 + 同 Space」）
实测**永不成立**（两个 surface 帧位完全相同）。它的替代是 1325/1326 交接边。

**设计上它应成为平台层的第三条 `reattach` 依据**，而非 ECS 层的 spawn 推理：

$$\texttt{reattach} \;=\; \underbrace{\text{retained anchor 匹配}}_{\text{对象仍在}} \;\vee\; \underbrace{\text{1325/1326 交接边}}_{\text{对象已换}} \;\vee\; \underbrace{\text{几何 bootstrap}}_{\text{启动期兜底}}$$

三条依据都在平台层内，上层只看到 `reattach()` 一个动词、一个布尔结果。

## 为什么这样切分是对的

**深度**：`reattach()` + `is_presenting()` 两个动词承载了「retained anchor / 交接边 /
几何 bootstrap / 唯一性校验 / 观察者重注册 / 缓存失效」全部复杂性。
上层从 6 处 tab 专属代码降到 0 处。

**删除测试**：删掉 `reattach()`，复杂性会在 reconcile、triggers、stacking 三处重新出现，
且各自需要重复「目标唯一」「观察者重注册」「缓存失效」的正确性推理。它值得存在。

**接缝已有**：`WindowApi` 是既有 seam，mock 已在用它。这**不是新增接缝**，是把
错误放在 seam 之上的逻辑挪到 seam 之下。没有引入第二套约定。

**测试面**：mock 实现 `reattach()`/`is_presenting()` 即可驱动全部上层路径 ——
`a_tab_bar_destroyed_then_rebuilt_does_not_add_a_column` 这条门禁
**正是通过 mock 表达「同一个实体换了 surface」**，与本设计同一形状。

## 对「legacy tab 布局」的处理

`Column::Tabs` / `StackItem::Tabs` 是**布局层**的 tab 概念，与新 native tab 不同：
它是 Spool 自己有意的分组（`convert_to_tabs`），不是 OS 的 tab。CONTEXT.md 已定：

> **Legacy Tab Layout**: ... Their first eligible member represents the item; inactive
> members are not independently moved. New native window discovery does not create these groups.

**本设计不动它。** 它不泄漏给上层（它是布局结构本身），且已冻结。若要彻底透明，
应作为独立的清理项，不与本设计混在一起 —— 否则无法归因。

## 实施顺序

1. **`is_presenting()` / `is_presenting_surface()`**：机械替换 3 处布尔判据，
   行为不变（纯重构）。可立即验证：全量测试应全绿。
2. **`reattach()`**：把 `replacement_source` + `adopt_window_representation` +
   `refresh_window_representations` 合并下沉。**此时才注册 1325**，
   交接边成为第三条依据。
3. **删列**：门禁 `a_tab_bar_destroyed_then_rebuilt_does_not_add_a_column` 转绿后
   才摘掉 `#[ignore]`。

第 1 步是安全的重构，第 2 步是行为变更。**不应合并为一次提交** —— 否则门禁转绿时
无法区分是「透明化」还是「交接边生效」。

## 未决问题（需操作者定夺）

1. **`WinID` 作为上层身份键**（`HashMap<WinID, Entity>`、`FocusRequest.window_id`）：
   本设计不改它。它表达的是「此刻寻址」，在换 surface 时由平台层维护一致性。
   但 `ObservedFocus::Tracked { window_id }` 这类**跨事件比较**的字段（如
   `stacking.rs:232` 拿它比对）会在换 surface 时失配 —— 这是第 1 步要处理的边界。
2. **`focus.rs` 的 `FocusRequest.incarnation`**：`incarnation` 是**surface** 哈希
   （`ax_window_incarnation(ax_element)`），换 tab 即变。焦点请求进行中换 tab 会
   使请求失配。本设计**未覆盖**，属独立问题。
3. **`WindowIncarnation` 加入 retained anchor 的语义扩展**：ADR 0012 §6.7 明确
   拒绝把 `WindowIncarnation` 重指锚点哈希（4 组消费者会静默失配）。
   本设计**遵循该决定**，不重指，而是通过 `is_presenting`/`reattach` 让消费者
   不再需要自己比较。

## 验收

- 第 1 步：`cargo test -p spool` 全绿，且 `grep` 确认上层不再出现
  `represented_window_id` / `retained_identity`。
- 第 2 步：门禁测试转绿（摘 `#[ignore]`），且**操作者实机手势**（收起→再加 tab）
  不再新增列；`docs/CONTEXT.md` 的 **Independent Window** 词条更新为
  「控制目标由平台层维护，上层只见一个窗口」。
- 两步都需要在**干净构建**上由操作者复测，不以 mock 通过代替。
