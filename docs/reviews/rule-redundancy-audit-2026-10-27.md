# Spool 规则重复 / 叠加 / 可简化点审计（只读）

- 基线：`main` HEAD = `132bc2b`（`Merge branch 'wxxxcxx/reveal-double-animation-fix'`，父提交 `2186dbf Reveal one target per intent`）
- 基线测试（本 worktree 实测，非引用旧文档）：`cargo test -p spool` → **1979 passed; 0 failed; 2 ignored; 31.91s**
- 本次为只读审计：**没有修改任何源码**，没有 commit，没有重启 service，没有操作窗口/Space。唯一写入是本文档（审计时写在 `/tmp/spool-rule-redundancy-audit.md`，现归档为 `docs/reviews/rule-redundancy-audit-2026-10-27.md`）。
- 所有结论均以 `file:line` 或测试名支撑。行号以 `132bc2b` 为准。
- 范围：`src/`（生产代码，测试仅用于证明规则被谁固定）+ `docs/`（CONTEXT / ARCHITECTURE / WINDOW_POLICY / ADR 0006·0011·0013·0017·0022·0023·0024·0025·0027·0028·0030·0031·0033·0034·0035 / reviews/architecture-refactor-review-2026-10-26.md）。

术语见文末术语表。

## 文档状态（先读这段）

- **基线**：`main` HEAD = `132bc2b`。下文所有 `file:line`、测试名与数量都以该提交为准。
- **历史快照**：这是 **2026-10-27** 的只读审计快照，记录当天代码的形状与当天的判断。它不是当前契约。
- **当前行为以代码、ADR、active docs 为准**：`docs/CONTEXT.md`、`docs/ARCHITECTURE.md`、`docs/WINDOW_POLICY.md` 与 `docs/adr/` 描述现在应该发生什么。本文与它们冲突时，以它们和代码为准。
- **后续执行顺序**（本报告归档时确定的顺序，取代下面 §推荐路线 里的切片编号顺序）：

  1. reveal 统一（表 A 的 A1，连带症状补丁 C1、C2、C3、C4）
  2. Tabs permit（A2）
  3. focus source（A3）
  4. height participation（A6）
  5. Floating / structural membership（A12、A13、A14）—— A12、A13、A14 均已实现（ADR 0041、ADR 0042、ADR 0043）

这 5 步没有点名表 A 里的 A5、A7、A8、A9、A11；它们不因这次排序而取消，仍按各自优先级单独处理。

- **本次归档范围**：只做文档搬运与格式修正。没有修改源码，没有执行本文提出的任何重构。

---

## 0. 总览：规则数量上的主要问题

先给结论性的数量，再解释哪一类是真的重复。

| 问题 | 当前规模 | 判定 |
| --- | --- | --- |
| “条带停在哪里”的决策点 | **6 个 reveal 系统 + 2 个命令直写点**，共用 1 个 `StripOffset`（`src/ecs.rs:530`）与 1 个写入函数（`src/ecs.rs:827`） | **真重复**：同一事实，3 种目标推导、4 种 viewport 来源 |
| Tabs 授权“是否仍当前”的比较 | **6 处**，字段子集各不相同（`focus.rs:1037-1043`、`focus.rs:1173-1177`、`tabs_runtime.rs:1515-1521`、`:1543-1549`、`:1583-1587`、`:1641-1652`） | **真重复** |
| `Floating` 的写入者 | **8 处**（1 个 canonical `write_decision` + 7 处直写） | **真重复**（placement 事实被当状态位随手写） |
| `LayoutStrip` 结构成员写入 | **19 处**，分布在 4 个文件（`triggers.rs` 6、`workspace.rs` 7、`systems.rs` 2、`native_space.rs` 4） | **真重复**：同一结构事实，19 个入口 |
| “平铺状态机”的记忆 | **2 份**：`Tiling.state` 组件 + `TabsRuntimeDiagnostics.item_states` 映射 | **真重复** |
| `strip.contains(entity)` 生产调用 | **91 处 / 20 个文件** | **部分重复**：其中“找 owner”约 15 处是真样板，其余是不同问题借用同一谓词 |
| “成员是否参与高度投影”的闭包 | **5 份拷贝 + 2 种语义**（`scroll.rs:333`、`:455`、`:789`、`layout.rs:3596`、`:3671` vs `layout.rs:770`、`:807`） | **真重复 + 条件漂移** |
| `state.is_tiled() && state.is_visible()` | **6 处**手写复合谓词 | **部分有意**：`Participation` 已给出两个分量，缺一个合成名 |
| “焦点由鼠标产生”的表示 | **2 个资源字段**（`SkipReshuffle` + `FocusFollowsMouse`），3 个写入点，2 个读取点 | **真重复**（一个事实两个名字，且有效期不同） |
| 文档重复维护的规则 | `docs/ARCHITECTURE.md:1025-1029` 的“两个写入者”与代码的 19 处冲突 | **文档漂移（数字）** |

三类要分开，避免过度重构：

1. **真重复（必须合并）**：同一事实有两套可写表示或两处必须同步的判断。上表第 1–6、9 行属此。
2. **部分有意（收口读写口，不动分层）**：分层合理，但同一个判断问题被多处各自回答（`is_tiled() && is_visible()`、`strip.contains` 的多种语义、`Participation` 之外的 `LayoutParticipants::contains`）。
3. **有意分层（不要动）**：`Floating`（placement 事实）vs `Tiling`（sticky 策略）vs `WindowVisibility`（平台可见性）vs `ParkedTile`（动作型 parking）；`enter_layout`（新到达）vs `PreviousTiledStrip`（恢复路线）vs 跨 Space 事务布局。见 §表 B。

一个必须说清的前提：**ADR 0036 不存在**。`docs/adr/` 最大编号是 `0035`。任务里提到的“纯 Space 切换不 reveal / 真实 focus change reveal / 跨 Space 焦点迁移不算用户 focus intent”这条边界，在当前 main 上**只实现了前两条**，第三条尚未有代码或 ADR：现在“跨 Space 焦点迁移”只被 `FocusCoordinator` 的 `has_pending_follow_for(space)` 局部抑制（`src/ecs/focus.rs:884`），它是**按 Space** 的压制，不是**按意图**的分类。§未决问题 3 给出可验证的判定方式。

---

## 表 A：可合并 / 可删除的规则

优先级含义：**P0 = 现在做（同一事实已有明确多写者且已产生症状）**；**P1 = 下一批（低风险收口）**；**P2 = 排期（涉及状态机/结构写入，需要先行切片）**。

### A1（P0）“条带静止位置”有 8 个决策点、3 种目标推导、4 种 viewport 来源

| 内容 | 证据 |
| --- | --- |
| 状态 | `StripOffset`（`src/ecs.rs:530`），文档称唯一写入方 `set_strip_offset`（`src/ecs.rs:783-792`、`:827-831`） |
| 决策点 1 | `autocenter_window_on_focus`（`src/ecs/focus.rs:851`）→ `scroll_into_view`（`:889`） |
| 决策点 2 | `scroll_strip_after_layout_change`（`src/ecs/layout.rs:3528`）→ `scroll_into_view`（`:3580`） |
| 决策点 3 | `reshuffle_layout_strip`（`src/ecs/layout.rs:3606`）→ `scroll_into_view`（`:3647`） |
| 决策点 4 | `ensure_visible_in_strip`（`src/ecs/layout.rs:3688`）→ **另一套推导**：`LayoutPosition.x + Position.x` 夹取（`:3722-3729`）→ `set_strip_offset`（`:3735`） |
| 决策点 5 | `reveal_focused_window`（`src/ecs/scroll.rs:287`）→ `scroll_into_view`（`:318`） |
| 决策点 6 | `prescroll_follow_target`（`src/ecs/native_space.rs:680`），其注释自陈 **“mirrors `autocenter_window_on_focus` minus the visibility gate”**（`:672`）→ `scroll_into_view`（`:724`） |
| 决策点 7 | 手势 `scroll_strip` → `set_strip_offset_clamped`（`src/ecs/scroll.rs:696`） |
| 决策点 8–9 | `Operation::Snap`（`src/commands/targeted.rs:146`）与 `Operation::Center`（`:218`）**直接** `set_strip_offset`，不 clamp、不读 published 投影 |

**为什么是同一事实**：只有一个状态（`StripOffset`）。三种推导是同一个问题的三个答案：
1. `published_column_positions`（`src/ecs/scroll.rs:213`，ADR 0035 规定的目标来源）；
2. `LayoutPosition + Position` 短差夹取（决策点 4）；
3. 裸偏移（决策点 8–9）。

viewport 有四个来源：`active_display.viewport()`（`focus.rs:888`）、strip 自身 display（`layout.rs:3631-3634`、`scroll.rs:300-303`）、`topology.attached_display_for_space`（`native_space.rs:711`）。

**已存在的症状证据**（不是推断）：
- `src/ecs/tiled_visibility.rs:210-211` 的注释写明：`finish_restore` 必须等物理目标替换 parking 目标，否则 “focus's ensure-visible pass would scroll toward the old sliver”。也就是说决策点 4 会读到 parking 时代的 `LayoutPosition`，作者用**顺序**（`src/ecs/layout.rs:339` 把 `finish_restore` 排在链尾）绕过，而不是修推导。
- `focus.rs:864` 的 tab 门槛读的是 `active_display.active_strip()`（当前活动条带），而 `:875` 找到的却是**任意包含该窗口的条带**；`focus.rs:888` 又用活动 display 的 viewport。三者可能指三个不同的东西（见 A4）。
- `scroll.rs:340-347` 声称 “Every decision about where the strip rests comes through here”，但 `targeted.rs:146`、`:218` 两条路径不经过它 —— 文档声称的不变量已被两处违反。

**建议单一入口**：一个请求值 + 一个 owner。

```rust
// 请求：谁要 reveal，为什么
enum RevealReason { ConfirmedFocus, Click, Command, StructuralChange, SpaceFollow }
struct RevealRequest { entity: Entity, reason: RevealReason }

// 唯一 owner：算目标 + 唯一写入
fn apply_reveal(world, strip: Entity, request: RevealRequest)   // 目标只取 published_column_positions
                                                                // 写入只经 set_strip_offset_clamped
```
- 目标推导统一到 `published_column_positions`（保留 ADR 0035 的“未发布就不动”）。
- 写入统一到 `set_strip_offset_clamped`（`src/ecs/scroll.rs:344`），删掉 `targeted.rs` 的两处裸写。
- “已完整可见不动”的短差语义合并为 `apply_reveal` 的一个模式，而不是另一套几何。

**收益**：删掉 3 份完全相同的“新激活条带跳过”守卫（`layout.rs:3541`、`:3625`、`:3706`，表达式逐字相同）；删掉 1 份 viewport 来源；消掉 2 处未 clamp 写入；`RestoringTile` 的顺序补丁（表 C-1）可以退役。

**风险**：中。点击 reveal 必须保留“焦点未确认也能动”的性质（ADR 0034）；`Visible` 模式的短差语义必须逐字保留（`src/tests/click_reveal.rs::clicking_a_fully_visible_tiled_window_does_not_move_the_strip`、`::clicking_a_tiled_sliver_reveals_its_column_without_confirmed_focus`）。命令 `Snap`/`Center` 的目标要显式表达成“带锚点的 reveal”，否则会被改成短差语义。

**建议优先级**：P0（分两片：先统一推导，再统一写入；见 §推荐路线 切片 1、2）。

---

### A2（P0）Tabs 授权“是否仍当前”：同一个栅栏写了 6 遍，字段子集各不相同

| 位置 | 比较的字段 |
| --- | --- |
| `src/ecs/focus.rs:1037-1043` | owned 身份、incarnation、selection_revision、presentation_generation、`register(permit)` |
| `src/ecs/focus.rs:1173-1177` | 同上 4 项 + `can_submit(permit)` |
| `src/ecs/tabs_runtime.rs:1515-1521` | `owned.presentation_generation == generation`（写入 `TabsOwned` 前的等价判断） |
| `src/ecs/tabs_runtime.rs:1543-1549` | `effects_allowed`、desired==owned、presentation_generation、selection_revision |
| `src/ecs/tabs_runtime.rs:1583-1587` | `mode==Enabled`、selection_revision、presentation_generation、owned 身份、incarnation |
| `src/ecs/tabs_runtime.rs:1641-1652` | selection_revision、presentation_generation、owned 身份、incarnation |

**为什么是同一事实**：都是问“这个 `TabsRaisePermit` 是否仍针对当前 (selection, generation, incarnation, ownership)”。ADR 0030 的 intent ticket 与 ADR 0011 的“这次编辑是否还是同一次”在这里被复制成 6 个子集。

**建议单一入口**：
```rust
impl TabsRaisePermit {
    fn is_current(&self, facts: &TabsAuthFacts) -> Result<(), TabsStale>;  // 一处实现
}
```
每个调用点只选择**失败后果**（`clear()` / `focus.requested.block("tabs_raise_stale")` / 静默返回），不再各挑条件子集。

**收益**：新增一个失效维度（例如 viewport 或 participant 集合）今天必须记得改 6 处；改完是 1 处。`ARCHITECTURE.md:118`-级别的“permit/stale generation 安全边界”描述才有唯一实现。

**风险**：低。这是纯谓词提取；`src/ecs/tabs_runtime.rs` 内联测试（`:2675-2806` revision 断言、`:3165` 手工构造 `TabsOwned`）与 `src/tests/command_dispatch.rs` 覆盖 permit 路径。

**建议优先级**：P0（最便宜的跨模块收口，可与 A5 同批）。

---

### A3（P1）“焦点由鼠标产生”有两个名字：`SkipReshuffle` 与 `FocusFollowsMouse`

| 角色 | 位置 |
| --- | --- |
| 读取 | `src/ecs/params.rs:47-49`（`ffm_flag`）、`:75-77`（`skip_reshuffle`） |
| 写入 | `src/ecs/mouse.rs:216-217`（同时设两个） |
| 清除 | `src/ecs/focus.rs:745-753`（`On<Add, FocusedMarker>` 观察者）与 `src/ecs/triggers.rs:299-300` |
| 消费 | `src/ecs/focus.rs:861`（是否重排/居中）、`:940-941`（是否把鼠标推到焦点窗口） |

**为什么是同一事实**：两者都由 `mouse_moved_trigger` 在**同两条语句**里设置，都表示“这一次焦点变化来自指针悬停”。它们的差别只是清空时机：
```rust
// src/ecs/focus.rs:749-752
if config.ffm_flag().is_none() { config.set_skip_reshuffle(false); }
config.set_ffm_flag(None);
```
当 `ffm_flag` 为 `Some` 时 `skip_reshuffle` **不被清空**，它的有效期于是变成“下一个 `FocusedMarker` 事件”，而事件何时生效取决于 Bevy 的 deferred 应用点。这是一条隐式的一事件生命周期，不是设计声明。

**建议单一入口**：把“来源”放到 `FocusCoordinator` 上（它已经拥有 `FocusRequestKind`，`src/ecs/focus.rs:739-743`）：
```rust
enum FocusSource { PointerHover, Click, Keyboard, Automatic, Restoration }
```
admission 时写入，读取者按语义询问（“要不要重排”、“要不要推鼠标”），删掉 2 个全局 flag 与 1 个观察者。

**收益**：删 2 个资源字段 + 1 个 `On<Add>` 观察者；把 `src/ecs/global_state` 级别的隐式时序变成可查询事实。

**风险**：低-中。观察者时序改变会动 `mouse_follows_focus` 的指针行为；`src/tests/interaction.rs` 有 ffm 相关用例。

**建议优先级**：P1。

---

### A4（P1）原生 tab 的 reveal 门槛有两个不同定义

| 位置 | 谓词 | 语义 |
| --- | --- | --- |
| `src/ecs/focus.rs:864` | `active_display.active_strip().tabbed(entity)`（`src/ecs/layout.rs:2574-2577`） | **任何** native tab group 成员都不 reveal |
| `src/ecs/native_space.rs:708` | `strip.is_inactive_tab(entity, focused)`（`src/ecs/layout.rs:2585-2588`） | 只跳过**非 representative** 成员 |

**为什么是同一事实**：两条都是“这次焦点变化要不要滚动条带”。对同一个 tab group 的代表窗口，`autocenter` 说“不动”，`prescroll` 说“动”。并且 `focus.rs:864` 检查的是**活动条带**，`:875` 使用的是**任意包含该窗口的条带**——跨显示器时这两个是不同的条带。

**后果（未验证但可判定）**：见未决问题 4：如果在可见 Space 内把焦点交给某个 native tab group 的代表窗口，而该列在视口外，则 `autocenter` 因 `tabbed` 直接返回，水平方向没有任何 reveal；纵向由 `ensure_focused_column_visible`（`src/ecs/layout.rs:742`）处理，它不检查 `tabbed`。两条 reveal 对同一事件采用不同资格。

**建议单一入口**：`LayoutStrip::reveal_eligible(entity, focused) -> bool`，把“是不是 tab group / 是不是非 representative / 是否属于本条带”合成一处，`autocenter` 与 `prescroll` 都调用它。

**收益**：删掉 1 组不一致门槛；让 `focus.rs:864` 的条带选择与 `:875` 一致。

**风险**：中（改变 tab group 的水平 reveal 行为，需要 `src/tests/native_tabs.rs` / `src/tests/native_focus.rs` 覆盖）。

**建议优先级**：P1（先加断言，再合并）。

---

### A5（P1）`focus_switch_eligible` 是 `Participation::is_tabs_participant` 的最后一个手写副本

| 位置 | 内容 |
| --- | --- |
| `src/ecs/tabs_runtime.rs:2181-2185` | `visibility.is_none() && !floating && !fullscreen && !parked && ineligible.is_none()` |
| 权威实现 | `src/ecs/participation.rs:256-263`（`is_tabs_participant`） |
| 同文件已有的适配器 | `src/ecs/tabs_runtime.rs:1778-1796`（`participation_of`），就在同一个 `windows.get(...)` 元组的 40 行之后被使用（`:2141-2143` 已解构出全部六个输入） |

**为什么是同一事实**：`docs/ARCHITECTURE.md:976-984` 的“已退役读取者”表格声明 `item_is_tabs_participant` / `command_window_is_switchable` 都改成了 `Participation::is_tabs_participant()`（`src/ecs/tabs_runtime.rs:1798-1804`、`:1853-1900` 确实是薄包装）。`focus_switch_eligible` 是表格里漏掉的一处：它手写了表格第一列那句话。

**建议单一入口**：`participation_of(range, visibility, floating, fullscreen, parked, tiling).is_tabs_participant()`。

**收益**：删掉最后一处手写副本，让 ARCHITECTURE 的表格成立；`src/tests/command_dispatch.rs:2388` 断言 `focus_switch_eligible` 处不变。

**风险**：极低（同一元组、同一谓词）。

**建议优先级**：P1（可与 A2 同批，改动 5 行）。

---

### A6（P1）“参与高度投影的成员”谓词：5 份拷贝 + 2 种语义

| 位置 | 谓词 |
| --- | --- |
| `src/ecs/scroll.rs:333-334` | `participants.contains(candidate) && windows.target_frame(candidate).is_some()` |
| `src/ecs/scroll.rs:455-457` | 同上 |
| `src/ecs/scroll.rs:789-791` | 同上 |
| `src/ecs/layout.rs:3596-3599` | 同上 |
| `src/ecs/layout.rs:3671-3674` | 同上 |
| `src/ecs/layout.rs:770` | **更宽**：`windows.get(candidate).is_some()` |
| `src/ecs/layout.rs:807` | **更宽**：`windows.get(candidate).is_some()` |

**为什么是同一事实**：全部作为 `effective_stack_heights_for(index, viewport, eligible)`（`src/ecs/height_intent.rs:715`）的过滤器，决定 `content_height` → `max_scroll` → **纵向 reveal 目标**。两组谓词会得到不同成员集，因此同一列在不同调用点可能有不同高度，进而不同 reveal 目标。前 5 处是同一个表达式逐字复制；后 2 处是同一问题的另一套答案（`ensure_focused_column_visible` 与 `clamp_column_scroll_offsets`）。

**建议单一入口**：`LayoutPlacement::height_eligible(entity) -> bool`（一个方法，两个参数已经在同一个 `SystemParam` 里：`src/ecs/params.rs:626-635`）。

**收益**：5 份拷贝变 1 份；把“宽/窄”两种语义显式化，或统一成一种（需要先决定无 `target_frame` 的成员是否参与；见未决问题 5）。

**风险**：低-中（统一会让 `ensure_focused_column_visible` 开始排除无目标 frame 的成员，可能改变 clamp 结果）。

**建议优先级**：P1。

---

### A7（P1）“条带 offset 的唯一 clamp 写入口”被两处绕过

| 位置 | 内容 |
| --- | --- |
| `src/ecs/scroll.rs:340-347` | 文档断言：“Every decision about where the strip rests comes through here, which is why no caller can park it out of range.” |
| `src/commands/targeted.rs:146` | `Operation::Snap`：`commands.set_strip_offset(strip_entity, IVec2::new(x, y))` |
| `src/commands/targeted.rs:218` | `Operation::Center`：同上 |

**为什么是同一事实**：都写 `StripOffset`，都该被 `scroll_range` 约束。这两处不经过 `set_strip_offset_clamped`，因此可以把条带停在范围外，直接否证 `scroll.rs:340-347` 的不变量。

**建议单一入口**：两处改调 `set_strip_offset_clamped`（需要把 `Windows` + `LayoutParticipants` 传入 `targeted.rs` 已有的 system param）。

**收益**：恢复一条已被文档声明的全局不变量；`Snap`/`Center` 落到范围外的情况消失。

**风险**：低（clamp 只在越界时改变结果）。

**建议优先级**：P1。

---

### A8（P1）“找到拥有这个窗口的条带”样板约 15 处

同一表达式 `strips.iter().find(|s| s.contains(entity))`（或 `.find_map(...)`）出现在：
`src/ecs/focus.rs:875`、`:945`、`:1057`；`src/ecs/layout_ops.rs:150`、`:184`、`:262`、`:294`、`:338`、`:361`；`src/ecs/window_frame.rs:437`、`:478`、`:513`；`src/commands/admission.rs:406`、`:907`；`src/ecs/layout.rs:755`。

**为什么是同一事实**：都是“这个窗口现在属于哪个条带”。目前没有 owner 方法，所以每个调用点自己写一遍过滤，并且各自决定“找不到怎么办”。

**建议单一入口**：`Strips::owner_of(entity) -> Option<(Entity, &LayoutStrip)>`（或放到 `LayoutPlacement` 上）。附带好处：能把“多个条带同时声明同一窗口”这一异常在一个地方命名。

**收益**：删 ~15 份样板；`strip.contains` 的 91 个生产调用点里，至少 15 个变成一次命名调用。

**风险**：极低（纯提取）。

**建议优先级**：P1。

---

### A9（P1）同一文件的“宽度投影是否可信”有两个不同条件

| 位置 | 条件 |
| --- | --- |
| `src/ecs/window_geometry.rs:314-320`（`observe_external_window_geometry`，`:197`） | `constrained \|\| width.slot != desired.0.width()` |
| `src/ecs/window_geometry.rs:491-496`（`settle_external_window_geometry`，`:453`） | 只有 `constrained` |

**为什么是同一事实**：两处都回答“这次外部几何样本能不能当作 authored 意图采纳”，都在同一 pipeline 的前后两段，却用不同条件。第一处更严（还比较 slot 与实际请求宽度）。结果是同一个手势在 observe 阶段被拒、在 settle 阶段被采纳，或反之。

**建议单一入口**：`column_width_for_adoption(strip, index, desired) -> AdoptionVerdict`，两个阶段都调用。

**收益**：一个手势一条判定；`src/tests/window_state_sync.rs`、`src/tests/height_intent.rs` 已覆盖两段，判定统一后才有单一解释。

**风险**：低-中（会改变某个阶段的采纳结果；必须先加“两段答案一致”的断言）。

**建议优先级**：P1（顺序：先断言，再统一）。

---

### A10（P2）平铺状态机有两个记忆

| 记忆 | 位置 |
| --- | --- |
| 组件 `Tiling.state` | `src/ecs/tiling_state.rs:48-56`，唯一写入 `write_decision`（`:190-221`） |
| 映射 `TabsRuntimeDiagnostics.item_states` | `src/ecs/tabs_runtime.rs:2128-2132`（读 prior）、`:2205`（写回）、`:2483-2489`（再次读 prior，**并回落到组件** `marked[0].1.state()`） |

**为什么是同一事实**：`observe_tiling_state(previous, eligibility)`（`src/tiling_core.rs:291`）需要“上一状态”。上一状态今天有两个来源：组件（只有 sticky 状态才有）与映射（所有状态都有）。`:2483-2487` 的 `unwrap_or_else(|| marked[0].1.state())` 就是“两个记忆谁说了算”的现场。

**建议单一入口**：一个 item 一个 owner。两个候选：
- 让 `Tiling` 在每个 item 上都存在（包括 `Tiled`），映射退化为诊断快照；或
- 保留映射为唯一记忆，`Tiling` 只做 sticky 投影（与 `ARCHITECTURE.md:1020-1029` 的“C3 未完成”描述一致）。

**收益**：state machine 的输入唯一；`Floating`/`Tiling`/诊断三者的“上一状态”不再可能分歧。

**风险**：中（涉及 demote/diagnose 两条路径与 `src/tests/participation.rs`）。

**建议优先级**：P2。

---

### A11（P2）“Space 是否可见”有两个表示，且有一个读取者用另一个

| 表示 | 位置 |
| --- | --- |
| 资源事实 | `NativeTopology::visible_space`（`src/ecs/topology.rs:311-313`）、`visible_display_for_space`（`:315-321`，**由前者定义**，两者一致） |
| 实体投影 | `VisibleNativeSpaceMarker`（`src/ecs/native_space.rs:1861-1864`、`:1890-1891`） |
| 用投影的读者 | `src/commands/column_width.rs:15-30`（`WidthEditPresentation.visible`） |
| 用资源的读者 | `src/ecs/focus/stacking.rs:59-61`、`src/ecs/tabs_bar/mod.rs:316-328`、`src/ecs/tiled_visibility.rs:115-121`、`src/ecs/native_space.rs:1500-1503` |

**为什么是同一事实**：marker 由 `reconcile_native_spaces` 从同一个 `should_be_visible` 派生，是资源事实的实体镜像。这不是“两套观察”，但**读取者必须挑一个**，而 `column_width` 是唯一挑投影的。两者在同一次 reconcile 内同步，因此今天不会分歧，但新增 gate 时选哪个没有规则。

**建议单一入口**：把 marker 降级为仅供查询投影使用，并在 `docs/ARCHITECTURE.md` 写明“门禁一律读 `NativeTopology`”；或反之让 `VisibleNativeSpaceMarker` 成为唯一读口。二选一，不要并存两种读法。

**收益**：门禁风格统一；`column_width` 的 reveal 与其他 gate 用同一个事实。

**风险**：极低。

**建议优先级**：P2（先写规则，再改一处）。

---

### A12（P2）`Floating` 有 8 个写入者

| 写入者 | 位置 | 入口语义 |
| --- | --- | --- |
| canonical | `src/ecs/tiling_state.rs:200-219`（`write_decision` 四个分支） | sticky 策略 |
| 直写 1 | `src/commands/targeted.rs:76` | `ToggleFloating` |
| 直写 2 | `src/ecs/layout_ops.rs:395`（`set_floating`） | Lua 布局操作 |
| 直写 3 | `src/ecs/triggers.rs:1723` | 生成时默认 |
| 直写 4 | `src/ecs/triggers.rs:1870` | `LayoutDecision::Defer`（apply_window_defaults） |
| 直写 5 | `src/ecs/triggers.rs:1883` | `LayoutDecision::Float`（apply_window_defaults） |
| 直写 6 | `src/ecs/triggers.rs:2095` | `LayoutDecision::Defer`（apply_window_positions） |
| 直写 7 | `src/ecs/triggers.rs:2111` | `LayoutDecision::Float`（apply_window_positions） |

**为什么是同一事实**：`Floating` 是 placement 事实（`docs/CONTEXT.md:27-30`），`Participation::is_floating()`（`src/ecs/participation.rs:200-202`）直接读它。`src/ecs/tiling_state.rs:22-26` 已声明“`write_decision` 是唯一改变 sticky record 并同步 `Floating` 的写入者”，但 7 个入口绕过它，各自决定“要不要同时把窗口移出/移入条带”——这正是 §表 B 中“正交”的 `Floating` 与 `Tiling` 之间**必须同步**的那一步没有单一 owner。

**建议单一入口**：一个 `apply_placement(entity, PlacementDecision)`，同时拥有 `Floating` 与结构成员关系；`Tiling` 仍只由 `write_decision` 写（保持正交）。

**收益**：把 7 处“插入 Floating 后忘了 strip.remove / 忘了 RetilePending”的潜在分歧收敛。

**风险**：中（浮动入口多，`src/tests/floating_windows.rs`、`src/tests/tiling.rs` 覆盖）。

**建议优先级**：P2（在 A13/A14 之前做）。

**已实现**：[ADR 0041](../adr/0041-placement-is-one-fact-and-one-writer.md) 把
11 个生产写入点收成一个 `placement::apply_placement`（`Float` /
`Deferred` / `Tile` 三个决策），`write_decision` 保留 sticky record 并委托
placement 部分。审计表中的 7 处直写之外，另有 retile 事务 2 处、tiled 收尾 1 处、
demotion 的结构编辑 1 处一并迁移。剩余非本项内容（A13 的双阶段落地、A14 的
结构成员命令面）未动。

---

### A13（P2）`apply_window_defaults` 与 `apply_window_positions` 两次应用同一个 `layout_decision`

| 阶段 | 位置 | Defer 的副作用 | Float 的副作用 |
| --- | --- | --- | --- |
| defaults | `src/ecs/triggers.rs:1865-1883` | `insert(Floating)` | 若 `reason != Rule` 则 `insert(Floating)`，随后做 grid |
| positions | `src/ecs/triggers.rs:2089-2114` | `insert(Floating).remove(WindowDefaultsApplied)` | `strip.remove(entity)` + `insert(Floating)` + `finish_pending_window_defaults` |

**为什么是同一事实**：两处都调用 `WindowProperties::layout_decision(window)`（`:1869`、`:2091`），对同一个三态（`Tile`/`Float`/`Defer`）做分支，但副作用集合不同（一个移出条带、一个不移；一个清 `WindowDefaultsApplied`、一个不清）。这是“同一个决策在两个阶段各自执行”的典型叠加：任何新增副作用都必须记得加两处。

**建议单一入口**：把“决策如何落地”收成一个 `apply_layout_decision(entity, decision, stage)`，两个阶段只在**允许做什么**上参数化，而不是各写一份分支。

**收益**：删掉 1 份三分支；把 `Floating` 与结构成员的联动集中（同时也是 A12 的前置）。

**风险**：中-高（admission 顺序敏感；`src/tests/window_policy.rs`、`src/tests/untracked_surface` 相关用例）。

**建议优先级**：P2（在 A12 之后）。

**已实现**：[ADR 0042](../adr/0042-one-landing-for-a-layout-decision.md) 把
“决策如何落地”收成一个 `placement::apply_layout_decision(commands, members,
decision, stage)`。三态只读一次；阶段差异放在显式的
`LandingStage`（`Defaults { frame_settled }` / `Positions { policy_owns_placement }`）
里，只表达“此刻允许哪些副作用”：defaults 阶段不写成员关系、rule 浮动保持
事务性；positions 阶段写 placement 并结算 defaults latch。
`WindowDefaultsApplied` 与 `finish_pending_window_defaults` 一并移入该入口，
两处调用点不再直接调用 `apply_placement`（`src/tests/placement.rs::one_landing_applies_a_layout_decision`
扫描固定这一点）。`Tiling` sticky 仍不进 `LayoutDecision`；policy 只作为 stage
的输入。本项未改动顺序：positions 阶段先做结构入列再落决策，无法解析唯一
Space 的窗口仍然保持 floating + pending。

---

### A14（P2）文档与代码在“结构成员写入者数量”上不一致

| 文档 | 声明 | 代码实际 |
| --- | --- | --- |
| `docs/ARCHITECTURE.md:1025-1029` | “structural membership still has two owners — `tabs_runtime::demote_ineligible_items` removes the item's members and `triggers.rs`'s retile path inserts them. Do not add a third membership writer.” | **19 处写入**：`triggers.rs:602, 870, 970, 1191, 2107, 2201`；`workspace.rs:203, 270, 404, 407, 743, 779, 920`；`systems.rs:432, 437`；`native_space.rs:1536, 1558, 1560, 1565` |

**为什么是同一事实**：全部写 `LayoutStrip` 的成员关系。文档把“两个”当成不变量写下来，而这条不变量在当前代码里既无法执行也无法审计；“不要加第三个写入者”因此没有约束力。

**建议**：先**改文档说实话**（19 处，按语义分组），再给结构编辑一个带原因的单一命令面（`MembershipEdit::{Enter, Leave, Demote, Retile, Park, Restore}`），让“写入者数量”成为可检查的数字。这是 A12/A13 的终点，不是起点。

**收益**：文档可信；未来“第三个写入者”变成可检查项。

**风险**：低（先只改文档）+ 高（改动本身）。

**建议优先级**：P2（文档部分可以立刻做）。

**已实现**：[ADR 0043](../adr/0043-membership-has-one-command-surface.md) 把结构成员
编辑收成 `src/ecs/membership.rs` 一个命令面。完成范围与未完成项分开记：

- **API（已实现）**：`MembershipEdit::{Enter{placement}, Restore{index},
  Leave{reason}}`，`reason` 是 `Departure::{Placement, Hidden, Fullscreen,
  SpaceChange, Retire, Retile, Handover}`；`apply` 对每个变体幂等，并返回
  `MembershipChange`（入列落到的 `ColumnId` / 离列前的 index），所以调用方
  不必再读一遍条带来写 `PreviousTiledStrip`。整条带的移动不伪装成单窗口编辑，
  而是命名 batch：`handover`、`extract`、`rebuild`、`admit_group`、
  `adopt_column`，另有 `leave_everywhere` 供 placement writer 使用。
- **迁移（已实现）**：生产代码现在有 15 个 `membership::apply` 调用点、12 个
  `membership::batch::` 调用点、1 个 `leave_everywhere` 调用点，均可用
  `rg 'membership::'` 枚举。审计表里的 19 处裸写入全部消失，A12 在
  `placement.rs` 增加的那 1 处改为 `leave_everywhere`，retile 事务的 2 处改为
  `Leave{Retile}` + `Enter`（`enter_layout` 委托 Enter）。demote 没有独立的
  `Demote` 变体，因为它经 `write_decision` → placement writer 到达条带，reason
  是 `Tiling` 记录而不是条带上的第二份理由。
- **例外（明确不迁移，已写进文档与扫描白名单）**：列/项排序
  `move_column_relative`（`src/commands.rs`）与 `swap_items`
  （`src/ecs/layout_ops.rs`、`src/commands/layout_edit.rs` 对条带克隆的事务性提案）
  只重排已在条带内的成员，不增不删；Bar 只读 `Query<&LayoutStrip>` 并在自己的
  window-set 模型里预览拖动，从不写条带。
- **可检查的数字（已实现）**：`src/tests/membership.rs::no_production_file_edits_a_strip_directly`
  扫描生产源码，除 `ecs/layout.rs`（原语 + `enter_layout`）与
  `ecs/membership.rs`（命令）外，任何文件对条带绑定调用
  `append`/`insert_at`/`insert_after`/`remove`/`append_column`/`append_strip`/
  `append_tab_group`/`insert_tab_group_at`/`take_windows_preserving_layout`
  都会失败。`docs/ARCHITECTURE.md` 的 “One command surface for structural
  membership” 一节列出当前 writer 清单与两条例外。
- **未完成（明确保留）**：`Floating` 仍不是派生查询面，placement writer 仍承担
  “撤出条带”的一半——那是 C3 读侧与 `Floating` 单一事实的剩余工作，不是本命令面
  的缺口。另外，**决策点数量没有减少**：19 处仍然是 19 处各自的语义判断（新窗口、
  retile、隐藏、全屏、Space 变更、销毁、handover、native rebuild），减少的是“能
  直接改结构的写入者”。把 19 处压成更少条目需要按生命周期重新设计，本项没有做，
  也不建议在没有行为测试护栏时做。
- **验证**：`src/tests/membership.rs` 12 个测试覆盖成员/列顺序、column identity、
  structure revision、native tabs/stack 权重、Enter/Restore/Leave 幂等、
  `handover` 重复成员不重复、`extract` 身份不复用、`rebuild` 保序、每个
  `Departure` 都被生产代码构造、parking 不写成员关系；行为回归由既有
  `window_insertion`、`layout_strip`、`tiled_visibility`、`hidden_space_layout`、
  `native_move`、`native_space_projection`、`space_handover_intake`、
  `floating_windows`、`placement`、`tiling`、`participation` 承担
  （`cargo test -p spool` 全量通过）。

---

## 表 B：应保留的正交规则（防止过度重构）

| 规则 / 符号 | 位置 | 为什么不能合并 |
| --- | --- | --- |
| `Floating`（placement 事实）vs `Tiling`（sticky 策略）vs `WindowVisibility`（平台可见性）vs `ParkedTile`（动作型 parking） | `src/ecs.rs:568`、`src/ecs/tiling_state.rs:48`、`src/ecs.rs`（`WindowVisibility`）、`src/ecs/tiled_visibility.rs:17` | 维度正交且**同时成立**：一个窗口可以同时“浮动 + 隐藏 + 被 parking + 有一次写入被暂停”。`Participation`（`src/ecs/participation.rs:189-296`）已是正确的合成方式：每个维度独立观察，问题按名字派生。合并成单一枚举会产生组合爆炸。`src/tests/participation.rs` 已钉住每个组合。 |
| `DesiredWindowFrame` / `PresentedWindowFrame` / `ObservedWindowFrame` | `src/ecs/window_frame.rs` | Bevy 变更检测是调度输入：`Changed<Bounds>` 触发 `ResizedWindows`（`src/ecs/layout.rs:111-119`）、`Changed<ObservedWindowFrame>` 参与 `position_layout_windows`。合成一个组件会让一次原生读回把布局标脏，违反 ADR 0001“观测不得成为意图”。（此结论沿用 2026-10-26 复审的评估 A，本次复核代码未变。） |
| `enter_layout`（新到达 / 显式 retile）vs `PreviousTiledStrip`（恢复路线） | `src/ecs/layout.rs:3379`、`src/ecs.rs:593`、写入点 `triggers.rs:947`、`workspace.rs:840`、`:911`、`native_space.rs:1597` | 两个**不同意图**：新窗口按“插入前焦点”落位（ADR 0033），恢复/隐藏归来按“离开前的列号”归位（连续性）。前者是结构决定，后者是记忆路线。`docs/WINDOW_POLICY.md` 的“离开前的列号不参与定位”只针对新窗口插入，两者不矛盾。 |
| `FocusRequestKind::{Explicit, Automatic}` + 单一 `focus_window_trigger` | `src/ecs/focus.rs:739-743`、admission `:970-1105` | 正面例子：所有焦点请求走一个 admission，只用 kind 表达“是不是新意图”。A3 建议的 `FocusSource` 应当**加在这里**，而不是新开一条焦点路径。 |
| `FocusSignal` 七态（`Resolve`/`Candidate`/`Tracked`/`Untracked`/`Unresolved`/`Withdrawn`/`Invalidated`） | `src/ecs/focus.rs:294-329` | 这是“证据强度”的分类，不是同一事实的多份表示：`Withdrawn` 与 `Invalidated` 的区别（临时撤下 vs 终态失效）直接决定后续 restore 是否被允许（注释 `:317-325`）。合并会让“一次最小化”变成“本会话永久不可恢复”。 |
| `LayoutParticipants::contains` vs `Participation::is_visible` | `src/ecs/params.rs:617-621` vs `src/ecs/participation.rs:214-216` | 前者问“投影能否给它一个槽位”（含 `WindowSpaceReassignmentPending` 与 `WindowUnavailable::excludes_from_layout_projection`），后者问“在不在当前平铺视图”（minimized/parked）。两者故意不同：被 reassignment 占用的窗口仍可“可见”，但不得参与投影。这是 A6 必须统一的是**过滤器的调用方式**，不是这两个谓词本身。 |
| `FloatReason`（准入：Rule/NotStandard/NoChrome/NotMovable/NotResizable） vs `FloatingReason`（策略：TooLarge/ConstraintConflict） | `src/window_policy/layout.rs:14-27` vs `src/tiling_core.rs:81-86` | 两个不同领域的“为什么浮动”：准入能力 vs 尺寸证据。前者不落盘（只在 `LayoutDecision` 里分支），后者必须记进 `Tiling`。名字只差一个字母是**命名风险**，建议改名（`AdmissionFloatReason` / `StickyFloatReason`），不是合并。 |
| `handover::blocked()` | `src/ecs/handover.rs:310-358` | 它问“身份证据是否仍然有效”，不是“此刻能否动作”。与 `TiledStacking::paused()`（`src/ecs/focus/stacking.rs:55-67`）合并会把身份证据压成可动作性。 |
| `WindowPlacementPending`（2 个 marker）与 `PendingGeometry`（5 个 marker） | `src/ecs/layout.rs:3506-3507` vs `src/ecs/focus/stacking.rs:18-25` | 问题不同：前者问“这个窗口是否已经有别的系统在负责放置”，后者问“几何是否在飞行中，z-order 要不要等”。条件集合不同是**正确**的；需要的是把两者的差异写清楚，而不是合并。 |

---

## 表 C：临时补丁 / 症状修复

判定标准：该守卫修的是“症状可见性”，而其注释/结构暴露出被掩盖的状态错误。

### C1 `RestoringTile` + `finish_restore` 的顺序补丁（掩盖 A1 的推导错误）

- 位置：`src/ecs/tiled_visibility.rs:80`（marker）、`:152-157`（插入）、`:215-228`（`finish_restore`）、`:339`-附近的链尾位置（注册在 `src/ecs/layout.rs:339`）。
- 注释自陈（`src/ecs/tiled_visibility.rs:210-211`）：“Focus only after the normal physical target has replaced the parking target. Otherwise focus's ensure-visible pass would scroll toward the old sliver.”
- **症状**：`ensure_visible_in_strip` 用 `LayoutPosition`（parking 之前的布局位置）推导目标。
- **根因方案**：让 reveal 一律读 `published_column_positions`（A1）。之后 `finish_restore` 不再需要为“别读旧位置”而排序，只需处理“恢复焦点”。
- 替代方案的代价：继续用顺序保证正确性，任何新增 reveal 写入者都必须重新推理一遍顺序。

### C2 三份“新激活条带跳过”守卫（掩盖“谁是这次 reveal 的 owner”未收敛）

- 位置：`src/ecs/layout.rs:3541`、`:3625`、`:3706`（表达式逐字相同：`active_marker.is_some_and(|m| m.is_added())`）。
- ADR 0035 只给 `scroll_strip_after_layout_change` 加了这一条（`:3541`），理由是“另外两处早已如此”。三份拷贝意味着第四个 reveal 路径仍会漏。
- **根因方案**：`apply_reveal` 在入口处统一判断“这一帧这一条带的激活是否刚发生”（A1）。

### C3 导航命令的 `focus_entity` + `ensure_visible` 双写（掩盖“一次意图一个目标”）

- 位置：`src/commands.rs:426`、`:484`、`:573`、`:677`、`:797`；`src/commands/layout_edit.rs:217-219`；`src/commands.rs:173-174`（同时 `reshuffle_around` 与 `ensure_visible`）。
- 注释（`src/commands.rs:669-676`）明确说明这是刻意双写：“Requested focus is already authoritative navigation state… the confirmed-focus path remains responsible for any configured auto-centering.”
- **症状**：`ensure_visible` 在 `Update` 用短差规则写一次目标；AX 确认后 `autocenter_window_on_focus`（`PostUpdate`，`focus.rs:851`）用 mode 规则再写一次。若两次不在同一帧（AX 确认的常态），条带会动画两次。
- **根因方案**：导航意图应表达为“带原因的一次 reveal 请求”（A1），由同一个 owner 决定短差还是 mode，而不是两条规则各写一次。
- **现状证据缺口**：`src/tests/command_dispatch.rs` 的 `FocusStep` 用例（如 `:1317`、`:1385`）只断言焦点，没有断言 `StripOffset` 写入次数。因此这一点目前**未被测试覆盖**，既不能说“已坏”，也不能说“无害”（见未决问题 2）。

### C4 `focus.rs:864` 的 `tabbed` 提前返回（掩盖条带选择错误）

- 位置：`src/ecs/focus.rs:864` 使用 `active_display.active_strip()`；`:875` 才找真正包含该窗口的条带；`:888` 使用活动 display 的 viewport。
- **症状**：用“活动条带/活动显示器”回答了三个不同问题（是否 tab group、哪条条带、哪个视口）。
- **根因方案**：先选条带（A8 的 `owner_of`），再从该条带取 display 与视口（A1、A4）。

### C5（避免误判）不是症状修复的两处

- `src/ecs/reconcile.rs` 的 `WindowUnavailable { Provisional, Absent }`：阶段 + 单一 epoch，正确形状（非补丁）。
- `src/ecs/window_geometry.rs` 的 `PendingGeometry` + 150 ms 静默期：一次手势一次布局提交，符合 ADR 0001（非补丁）。

---

## 推荐路线：5 个最小切片（按依赖排序）

每片都可独立回滚；顺序保证后一片不依赖前一片的“未来形态”。

### 切片 1 — 统一“参与高度投影的成员”谓词（A6）+ 最后一处手写 participation（A5）
- 改动：新增 `LayoutPlacement::height_eligible(entity)`；`scroll.rs:333/455/789`、`layout.rs:3596/3671/770/807` 全部改调；`tabs_runtime.rs:2181-2185` 改调 `participation_of(...).is_tabs_participant()`。
- 测试：`cargo test -p spool -- tests::participation:: tests::command_dispatch:: focus_read_path::`；新增一条“同一 fixture 上宽/窄两种谓词答案一致或差异被显式断言”的测试。
- 回滚：单 commit；两个改动互相独立（A5 可单独回滚）。
- 完成判据：`eligible: &impl Fn(Entity) -> bool` 的调用点只剩 1 种表达式；`focus_switch_eligible` 不再手写五个布尔。

### 切片 2 — 收口条带 offset 写入（A7 + A8）
- 改动：`targeted.rs:146/218` 改经 `set_strip_offset_clamped`；新增 `Strips::owner_of`，替换 A8 列出的 15 处。
- 测试：`cargo test -p spool -- tests::interaction:: tests::navigation:: command_dispatch::`；新增“Snap/Center 不会把 offset 停在范围外”的断言。
- 回滚：两处独立可回滚。
- 完成判据：`rg "set_strip_offset\(" src` 的生产调用点只剩 `scroll.rs` 与 `layout.rs:3735`；`strip.contains` 的 owner 样板消失。

### 切片 3 — 统一 reveal 目标推导（A1 第一半 + C1 + C4）
- 改动：`ensure_visible_in_strip`（`layout.rs:3688`）与 `prescroll_follow_target`（`native_space.rs:680`）改为调用 `scroll_into_view` 的同一实现（含“未发布就不动”）；三份 active-marker 守卫合并为一个入口判断；`focus.rs:864/888` 改为先选条带再取视口。
- 测试：`cargo test -p spool -- tests::reveal_target:: tests::click_reveal:: presentation_hold::`（基线 37 项已全绿，作为对照）；新增“点击一个宽度未发布的列时 offset 不动”的用例（当前只有 `reveal_target.rs:215` 覆盖 focus 路径）。
- 回滚：逐系统回滚；`RestoringTile` 的删除放在本片最后一步，若失败只回滚该步。
- 完成判据：`LayoutPosition` 的生产读取点只剩 `targeted.rs:135/205`（或被切片 4 一并消除）；`tiled_visibility.rs:210-211` 的顺序注释可以删除。

### 切片 4 — 命令锚点目标的显式化（A1 第二半 + A11）
- 改动：`Snap`/`Center` 表达成“带锚点的 reveal 请求”，不再用 `layout_position` 反解 offset；`column_width.rs:15-30` 改读 `NativeTopology`。
- 测试：`cargo test -p spool -- tests::display_commands:: tests::layout_ops::`；新增“Center 目标等于 published 投影中心”的断言。
- 回滚：独立。
- 完成判据：`windows.layout_position()` 的生产读取点归零；`VisibleNativeSpaceMarker` 只剩展示用途。

### 切片 5 — Tabs 授权栅栏合一（A2）
- 改动：`TabsRaisePermit::is_current(&TabsAuthFacts)`；6 处调用点只保留“失败后果”。
- 测试：`cargo test -p spool -- tabs_runtime:: command_dispatch:: native_focus::`（`tabs_runtime.rs` 内联测试约 2800 行，含 `:2940`、`:3359` 的“不满足资格时不动作”用例）。
- 回滚：纯谓词提取，单 commit 可整体回滚。
- 完成判据：`presentation_generation ==` 与 `selection_revision ==` 的生产比较点各只剩 1 处（在 `is_current` 内）。

**明确不建议当前做**：A10（状态机双记忆）、A12/A13（浮动与结构成员收口）、A14 的结构改动。三者都要求先有“结构成员单一命令面”，属于同一项工作的三个后段；先做会把风险堆在一个改动里。

---

## 未决问题（8 个，均可验证）

1. **点击 reveal 是否也会产生第二动画？**
   `ensure_visible_in_strip`（`src/ecs/layout.rs:3688`）用 `LayoutPosition` 推导，`scroll_into_view`（`src/ecs/scroll.rs:183`）用 published 投影。构造：列宽未发布（参考 `src/tests/reveal_target.rs:115` 的 `block_column_width_intent`）+ 点击该列 → 统计 `StripOffset` 写入次数。期望 1 次，若为 2 次则 A1 的“点击路径”确实被 ADR 0035 遗漏。

2. **导航（FocusStep）是否产生两个目标？**
   `src/commands.rs:677` 先 `ensure_visible`（Update 短差），AX 确认后 `autocenter_window_on_focus`（PostUpdate，mode）。构造：`position_mode = Center` + 条带位移使目标离屏 + `FocusStep(Next)`，断言整个过程中 `StripOffset` 只被写一次且等于 mode 目标。当前无测试断言水平 offset（`src/tests/command_dispatch.rs` 的 FocusStep 用例只断言焦点）。

3. **“跨 Space 焦点迁移不算用户 focus intent”目前的实际判据是什么？**
   代码里只有 `has_pending_follow_for(space)`（`src/ecs/focus.rs:884`）与 `PendingFollow` 的可见性/超时（`src/ecs/native_space.rs:1690-1700`），两者都是**按 Space**、**按时间**的压制，没有“这次焦点变化是否由用户发起”的分类。可验证方式：构造“Follow 已过期但焦点仍迁移”（`FOLLOW_TIMEOUT` 之后）的序列，观察是否仍触发 reveal。结论应写进一个新的 ADR（0036 尚未存在）。

4. **native tab group 的列在可见 Space 内是否永不水平 reveal？**
   `src/ecs/focus.rs:864` 对所有 tab group 成员提前返回。构造：3 列、第 3 列是 2 个 native tab 的 group、条带停在 0、把焦点给该 group 的代表窗口 → 断言 `StripOffset.x` 是否移动。若不动，这是 ADR 0035 §3“confirmed focus owns the final target”的一个例外，需要写进文档或修掉。

5. **两种 `height_eligible` 语义哪一个是对的？**
   `layout.rs:770/807` 用 `windows.get(candidate).is_some()`，其余 5 处用 `participants.contains && target_frame.is_some()`。构造：一个成员有 `WindowSpaceReassignmentPending`（有 `get` 无 `participants`）+ 一个成员无 `DesiredWindowFrame`（有 `participants` 无 `target_frame`），比较两条路径算出的 `content_height` 与 `column_scroll_target`。答案决定 A6 是“统一”还是“显式分两个模式”。

6. **`diagnostics.item_states` 与 `Tiling.state` 会不会在长会话里分歧？**
   `src/ecs/tabs_runtime.rs:2483-2487` 明确从映射回落到组件。可验证方式：对 `(状态序列, 证据序列)` 做属性测试，断言“由映射推进的状态”与“组件承载的状态”在每一步相等；分歧即 A10 的实证。

7. **`Floating` 的 7 个直写点里，哪些会造成“浮动但没有 sticky 记录、也没有移出条带”的组合？**
   断言候选：`Floating` 存在时，`strip` 成员关系必须为假，或 `Participation::class()` 必须是 `Floating`/`Excluded` 之一；`src/ecs/triggers.rs:1870`（Defer 分支）既不 `strip.remove` 也不设 `RetilePending` 的子路径值得单独检查。

8. **`merge_axis_evidence` 的 `Unknown` 短路是否仍是未被承认的规则缺口？**
   `docs/WINDOW_POLICY.md:157` 明写“当前代码缺口：现有 `merge_axis_evidence` 遇任一 `Unknown` 会先返回 Unknown，因而会吞掉同轴 known-too-large 的 sibling 证据；Slice A 必须先加上述 pre-merge short-circuit”。本次复核：`src/axis_fit.rs:296-302` 仍然先返回 `Unknown`，调用点 `src/tiling_core.rs:269-270`、`src/ecs/tabs_runtime.rs:2339` 均无 pre-merge 短路。所以**文档仍然诚实**，但这条“已声明未实现”的规则需要一个 owner 与截止位置，否则它会一直躺在文档里。

---

## 术语表（Glossary）

1. `owner`（唯一写入方）：某个事实只允许一个模块写，其它模块只读；本文用它判断是否多写入者。
2. `marker`（标记组件）：Bevy ECS 里不带数据、靠存在与否表达状态的组件。
3. `intent`（作者意图）：用户/配置/命令要求的状态，例如 `DesiredWindowFrame`、`WidthIntent`。
4. `observation`（原生观测）：macOS 实际读回的事实，例如 `ObservedWindowFrame`、`NativeWindowSizeRange`。
5. `projection`（投影）：从状态派生、可被覆盖重算的值，例如 `DesiredWindowFrame`、`published_column_positions`。
6. `reveal`（把目标滚入视口）：让条带或列滚动以使某个窗口完整可见；本文中“目标推导”指用哪套投影算这个终点。
7. `published projection`（已发布投影）：渲染方已给出 frame 的列前缀，止于第一个宽度意图未解析的列（`src/ecs/layout.rs:2491`）。
8. `anchored projection`（有锚定投影）：每个列都给出位置，未解析的列用观测宽度兜底，只作边界不作目标（`src/ecs/layout.rs:2460`）。
9. `guard`（闸门）：写入或动作前的条件块。
10. `staleness fence`（失效栅栏）：用修订号/世代号判断“这个请求是否还针对当前状态”。
11. `sticky`（粘滞）：状态一旦确立就保持，直到显式请求改变（ADR 0024 的 `FloatingFitRecovered`）。
12. `participation`（参与）：一个被跟踪窗口此刻在平铺视图中的身份，`src/ecs/participation.rs` 是唯一读取实现。
