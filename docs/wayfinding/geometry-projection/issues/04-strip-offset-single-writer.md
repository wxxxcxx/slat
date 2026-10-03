# 条带偏移的写入权收进一个地方

Id: 04
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [从状态到桌面布局](../map.md)
Blocked by: none

## Question

条带偏移是**一个值的两种含义共用一个字段**：`Position`（条带实体上）既是被保留的落位，又是当前呈现的位置。九个写入点各自决定它，谁都不知道别人也写了。03 号票只让其中两个（位置模式与曝光）遵守同一条规则，其余仍是各写各的。本票决定这个值的**唯一产出者**是谁、以及呈现层怎么与它分开。

## 现状（只读核对，基线 `7ed7515`）

### 写入点（生产，含行号）

**A. 定"条带该停在哪"（各有一套规则）**

| 位置 | 触发 | 规则 |
|---|---|---|
| `focus.rs:896` `autocenter_window_on_focus` | `Added<FocusedMarker>` | 位置模式（center/left/right/visible/packed） |
| `layout.rs:1844` `derive_strip_offset` | `Changed<LayoutStrip>` | 连续性（布局变化时保持焦点窗口不动） |
| `layout.rs:363` `display_viewport_changed` | 显示器几何变化 | 平移（同一个决定换到新坐标） |
| `window_geometry.rs:605` | 平铺窗口的外部缩放手势 | 把宽度变化吸收进偏移 |
| `commands/targeted.rs:154` | `Snap` 命令 | 贴边 |
| `commands/targeted.rs:229` | `Center` 命令 | 居中 |

**B. 定"让某个窗口够得着"**

| 位置 | 触发 | 规则 |
|---|---|---|
| `layout.rs:1943` `reshuffle_layout_strip` | `ReshuffleAroundMarker` | 焦点窗口→位置模式；非焦点→夹进视口（03 号票后的形态） |
| `layout.rs:2001` `ensure_visible_in_strip` | `EnsureVisibleMarker` | 最小滚动，让新槽位进屏 |

**C. 临时覆盖（偷看）**

| 位置 | 触发 | 行为 |
|---|---|---|
| `scroll.rs:295` `apply_scrolling_constraints` | 手势进行中 | 手势每帧把 `scroll.position` 写进 `Position.x` |
| `scroll.rs:90` `restore_retained_offset` | `Scrolling` 被移除 | 把 `Scrolling.retained` 写回 `Position.x` |

### 三个已确认的问题

1. **`Position` 同时是被保留值与呈现值。** 手势期间"落位"实际存在 `Scrolling.retained` 里，其余时间存在 `Position` 里 —— 同一个概念有两个家，取决于此刻有没有手势在跑。

2. **已实测确认：手势期间的布局变化被陈旧的 `retained` 吞掉。** `Scrolling.retained` 全仓库只有 `scroll.rs:88`（还原观察者）读它，所以手势期间写入 `Position` 的任何新落位，都会在手势结束时被覆盖回去。

   实测（`position_mode = "center"`，3 窗口，焦点在最后一列，删掉它左边宽 400 的列；连续性本应把偏移 +400 以保持焦点窗口不动）：

   ```
   无手势:  offset −488 → −88   (delta +400，连续性正确)
   有手势:  offset −488 → −488  (delta 0，连续性被吞掉)
   ```

   即：手势期间删列，焦点窗口在手势结束时**会跳回原位**。

   **这是本会话引入的**（`eac688e`，ADR 0014 的偷看还原）。那个改动修好了"滚动会永久改变落位"，代价是引入这一条。**且在 harness 里可复现**，所以能写出有鉴别力的回归测试。

3. **`Position.y` 也被多方写。** 有的写 `Origin::new(x, display_bounds.min.y)`（`layout.rs:1940`），有的保留 `position.0.y`（`focus.rs:896`）。y 的写入权同样不清晰。

### 消费者

`render_desktop_layout` 把条带的 `Position` 当作**输入**（`offset`），所以呈现层读的正是这个混合值 —— 渲染因此依赖"此刻 `Position` 恰好是被保留值"，而那是巧合，不是保证。

## 待裁决

1. **一个派生函数**（把 Render 的模式用到条带上）：`derive_strip_offset(layout, focus, mode, current, requests…) -> StripOffset`，每帧算一次，由一个系统写入。八个 A/B 写入点变成它的**输入**，优先级只在这一个函数里、可脱离 Bevy 测试。改动最大，触发模型从"事件驱动"变为"每帧派生"。
2. **拆分保留值与呈现值**（两层）：新增 `StripOffset`（保留，A/B 写它）；`Position` 成为呈现值，由**一个**系统算成 `偷看值 ?? StripOffset`。偷看层从此显式（它本来就是隐式的）。**但这条本身不解决 A 组内部六个写者的优先级** —— 那仍需一条规则。
3. **一个 reducer**：A/B 写入点变成"请求"，一个系统按文档化的顺序施加。改动面居中，优先级显式。

（倾向：**2 与 1 合并** —— 先拆出保留字段，再让**一个**函数产生它。3 是同一结果的另一种机制，但引入了请求队列这套机器；2 单独做则只搬家不解决冲突。）

## 边界

- 不重开 ADR 0014 关于"偏移是保留状态"的裁决；本票是它的收敛。
- 不重开 03 号票已定的规则（焦点窗口归位置模式、非焦点曝光夹取）。
- 不改 `PositionMode` 的五个语义。
- 不动 `Position`/`Bounds` 对 `LayoutStrip` 的临时输入角色（ADR 0001 已记）。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试需有鉴别力（在旧代码上失败）：至少覆盖"手势期间发生布局变化后，落位是新的而不是被陈旧 `retained` 覆盖"，以及"A 组任两个写者同时想写时，结果由那一个函数决定"。

## Resolution

用户 2026-10-02 选择选项 B（拆字段 + 一个函数收口），已实施。

**改动**：

1. 新增 `StripOffset(pub Origin)` 组件（`src/ecs.rs`），在 `spawn_layout_strip` 与 `Position` 同时播种。
2. 新增 `SpawnCommandsExt::set_strip_offset` —— 保留偏移的**唯一**写入者：写 `StripOffset` 并同时请求呈现（`RepositionMarker`），因为条带是动画趋近而非跳变。
3. 六个"定条带停在哪"的写入点改走它：`derive_strip_offset`、`autocenter_window_on_focus`、`reshuffle_layout_strip`、`ensure_visible_in_strip`、`targeted.rs` 的 Snap 与 Center。`display_viewport_changed` 的平移是就地更新保留值（它已持有 `&mut`）。
4. 这些规则的**读取**改为 `StripOffset` 而非 `Position` —— 决定因此基于"上一次决定"，而不是动画中途的帧。
5. `Scrolling.retained` **删除**。偷看结束时读**当前**的 `StripOffset`，而不是手势开始时捕获的快照。

**修掉的缺陷**（本会话 `eac688e` 引入，见上"已确认的问题"第 2 条）：手势期间的布局变化现在能落到保留值上。

回归测试：`ecs::scroll::tests::a_layout_change_during_a_peek_survives_the_release` —— 手势进行中删掉焦点列左边的列（宽 400），释放后保留偏移必须是 `before + 400`。鉴别力已验：让保留值不再被维护，该测试变红。

**测试适配（编码旧模型的夹具）**：`viewport_rebase_accepts_a_wide_translation_when_both_results_fit`、`reshuffle_handles_discarded_y_translation_and_full_range_movement`、`test_repeated_external_focus_reshuffles_already_focused_window` 三处，原先把"条带被位移"表达为改 `Position`；新模型下那属于保留值，夹具已相应改为设置 `StripOffset`（场景与断言不变）。

**验证**：`cargo test -p spool` 1393 通过 / 0 失败；两套 clippy 与 `fmt --check` 干净。真机：位置模式两列 east/west 往返 8 次全部居中 0 异常。

**仍未做**：`Position` 作为呈现值仍由两条路径写（动画与偷看），但它们现在语义正交——偷看在手势期间覆盖呈现，动画在其余时间趋近保留值。把这两者也收成一个系统未做，本票未主张需要。

### 补记：漏掉的一个写入者（2026-10-02）

本票正文的 A 组列了七个写入点（含 `window_geometry.rs:605`），实施时**漏掉了它**——左边缘 resize 手势结算时仍写 `Position`（呈现值），而所有规则已改读 `StripOffset`。后果：该调整只活在呈现值里，下一个从保留值重算的规则会把它冲掉。

由 `left_edge_resize_keeps_the_shared_boundary_stable_until_settle` 抓出（实施后该测试变红），已修：结算现在是**双写**——保留值与呈现值都直接写。

这里对"唯一写入者"做了一个**有意的例外**，理由记录在此：手势结算是一次直接操作的收尾，用户刚松手，它必须**立即**生效而不是动画（该测试正是断言邻列不动）；而 `set_strip_offset` 是命令式的（经 `Commands` 延迟），在链上会被同帧的 `derive_strip_offset` 读到旧值。所以这一处走直接写。判据是"同一类写入者"——它决定的是保留落位，与其余六处同类——而非机械的一处一写。
