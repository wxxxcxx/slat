# pending 几何的累加基准不再借用 DesiredWindowFrame

Id: 02
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [从状态到桌面布局](../map.md)
Blocked by: 01

## Question

01 号票裁决 4 要求把 `RepositionMarker`/`ResizeMarker` 从"写目标"改为"写输入状态"。实施时只做到 4/6：`window_frame::apply_window_frame_requests` 仍写 `DesiredWindowFrame`。原因是 `Windows::moving_frame` 读该字段作为"同一批命令内 pending 几何的累加基准"。本票决定这个基准搬到哪里。

## 现状（只读核对，基线 `a09ed2f`）

1. **`DesiredWindowFrame` 承载两个含义。**
   - Render 的产出：`layout::position_layout_windows` → `apply_frame_changes`（[layout.rs:2084](../../../../src/ecs/layout.rs)）为 strip 的每个成员写它。
   - pending 几何的累加基准：`apply_window_frame_requests`（[window_frame.rs:177](../../../../src/ecs/window_frame.rs)）写它，`moving_frame` 读它。

2. **`moving_frame` 有 13 个消费点，横跨 5 个模块**（[params.rs:497](../../../../src/ecs/params.rs) 定义）：
   `layout.rs:1794/1810/1878`、`scroll.rs:286`、`focus.rs:863/870/937`、`tiled_visibility.rs:61/182`、`commands/targeted.rs:130`。
   它的形状是"desired 优先，否则退回 `Position`/`Bounds`，再叠加本批 marker"：

   ```rust
   let frame = match desired {
       Some(desired) => desired.0,
       None => checked_window_frame(origin.0, size.0)?,
   };
   // 再叠加 reposition / resize
   ```

   所以"目标"与"还没提交的意图"在这个函数里被当成同一个东西读。

3. **marker 适配器也写 `Position`/`Bounds`**（[window_frame.rs:196](../../../../src/ecs/window_frame.rs)），而 `apply_frame_changes` 对 strip 成员只写 `Position`（写目标），**不写 `Bounds`**。两个写入者对同一组字段的覆盖范围不同——这是"一件事两处表达"的具体形态。

4. **浮动路径的重复最明显**：`commands/targeted.rs` 的 Move/Snap/Center/Maximize 对浮动窗口**同时**调用 `floating_geometry::set_floating_frame`（意图）和 `reposition_entity`/`resize_entity`（marker → desired）。代码注释自陈："The effect keeps its pending overlay (two moves in one batch accumulate); the intent records where the window should be."

5. **写在窗口实体上的 marker 生产者**（生产代码，条带自身的位移不计入）：
   `commands/targeted.rs:122/139`（浮动 Move/Snap）、`commands.rs:826`（`apply_column_sizes`，浮动 maximize）、`ecs/triggers.rs:909/910/926/932`（新窗口 grid 布局与浮动尺寸钳制）、`ecs/triggers.rs:1232`、`ecs/workspace.rs:1143`（Space 交接恢复）、`ecs/layout_ops.rs:322/323`（Lua `SetFrame`，已限定浮动）。

6. **实验证据**：删掉适配器里的 `desired` 写入后，恰好 5 个测试变红，全部是浮动/脚本路径：
   `floating_geometry::a_targeted_floating_command_states_the_intent`、
   `layout_ops::script_frame_accepts_negative_origins_and_normalizes_empty_dimensions`、
   `layout_ops::script_invalid_frame_does_not_discard_an_earlier_valid_request`、
   `tiling::shared_move_resize_and_maximize_actions_dispatch_for_floating_windows`、
   `window_state_sync::floating_move_notification_adopts_the_complete_observed_frame`。
   **无一涉及平铺布局目标**——平铺路径确实由 Render 独占（适配器在 `Update` 链中位于 `position_layout_windows` 之前，Render 随后重写每个成员）。
   **失败的具体机制尚未查明**（只确认了"去掉就红"与"限于浮动/脚本"）；实施前应先查清，因为它决定选项 B 是否可行。

## 为什么要做

裁决 1 的意图是"整张桌面的目标"成为单一值，而 `DesiredWindowFrame` 降级为它的下游投影。现在该字段同时是"Render 的产出"和"本批命令的累加基准"，所以它既不是纯粹的下游投影，也无法保证"读它 = 读当前目标"——一个正被 marker 覆盖的窗口，读它得到的是尚未提交的意图。

这不是纯美观问题：`moving_frame` 的 13 个消费点里，`focus.rs` 用它算位置模式的列宽、`scroll.rs` 用它决定滚动吸附、`tiled_visibility.rs` 用它决定停放侧——它们都在读一个可能尚未成为目标的值。今天这些调用点都在同一帧的 marker 之后，所以结果正确；但这个正确性依赖调用顺序，不依赖类型。

## 已实施：选项 1（2026-10-02）——裁决 4 完成

**改动**：

1. `LayoutOp::SetFrame`（[layout_ops.rs:308](../../../../src/ecs/layout_ops.rs)）现在陈述浮动意图：
   `floating_geometry::set_floating_frame(commands, entity, target)`，与 keybinding 的浮动 Move/Snap/Center/Maximize 一致。越界帧由 `derive_floating_frames` 夹进可用视口，并按既有模型记为 `clamped_to_viewport` 修复。
2. `apply_window_frame_requests`（[window_frame.rs:169](../../../../src/ecs/window_frame.rs)）**不再写 `DesiredWindowFrame`**，其查询里该字段一并移除。标记路径从此只写输入状态（`Position`/`Bounds`/`PresentedWindowFrame`/`WindowFrameMotion`）。

**结果**：裁决 4 的两个缺口都已关闭。`DesiredWindowFrame` 的生产写入者现在只剩：

| 写入者 | 性质 |
|---|---|
| `layout.rs:2106/2110`（`apply_frame_changes`） | 平铺目标的派生 |
| `floating_geometry.rs:271`（`derive_floating_frames`） | 浮动几何意图的派生 |
| `systems.rs:1997`（默认事务） | 采纳已确认几何为状态 |
| `systems.rs:2021`（浮动指针 resize） | 采纳已确认几何为意图 |
| `window_frame.rs:226`（`seed_observed_window_frame`） | 出生时的观测种子 |

**没有一个代表"命令批次排队的几何"** —— 这正是裁决 1 与裁决 4 想要的状态。`moving_frame` 仍读该字段，但它读到的值不再有歧义。

**行为变更（用户裁决取舍）**：脚本 `SetFrame` 到屏幕外的帧现在会被夹回可用视口，不再原样保留。测试已按新契约改写为 `script_frame_states_the_intent_and_is_clamped_into_the_display`（同时断言意图被陈述与投影出的目标一致，覆盖越界夹取与空/负尺寸归一化两种情形）。

## 已实施：种子的读取来源（2026-10-02）

**改动**：`derive_floating_frames`（`floating_geometry.rs:190`）播种第一份意图时，从窗口自身的逻辑几何取，即 `frame_at(position.0, bounds.0)`；`DesiredWindowFrame` 不再参与播种。

**票内原假设被实测推翻一处**：原来说"取 `ObservedWindowFrame`（或 `Position`/`Bounds`）"。实测证明 `ObservedWindowFrame` **是错的来源**——窗口刚变成浮动时，平台仍报告它的平铺矩形：

```
SEED: observed=(400,20..800,768)   ← 满高（还没真的搬过去）
      pos/bounds=(432,52..832,650) ← 浮动几何，正确
      desired=(432,52..832,650)    ← 此刻也正确（适配器写的）
```

用 observed 播种会让种子取到满高矩形，反而弄坏 4 个原本通过的测试。所以只有 `Position`/`Bounds` 是可靠来源。

**回归测试**：`tests::floating_geometry::a_first_floating_intent_seeds_from_the_held_geometry_not_a_queued_frame`。反向验证：把种子改回 `desired` 即变红。

**对适配器那处写入的影响**：去掉 `apply_window_frame_requests` 的 `desired` 写入后，失败数从 **5 降到 1**（原机制已消除）。

## 剩下的 1 个失败揭示新缺口（待裁决）

`: tests::layout_ops::script_frame_accepts_negative_origins_and_normalizes_empty_dimensions`

**根因**：Lua 的 `LayoutOp::SetFrame`（[layout_ops.rs:308](../../../../src/ecs/layout_ops.rs)）**从不写浮动意图**，只发 marker：

```rust
commands.reposition_entity(entity, origin);
commands.resize_entity(entity, size);
```

而其他所有浮动编辑都调 `floating_geometry::set_floating_frame`（`targeted.rs` 有 5 处）。所以 SetFrame 一直靠适配器写 `DesiredWindowFrame` 生效——这是"两处表达"的最后一个依赖方。

**为什么不能顺手加**：一旦 `SetFrame` 陈述意图，`derive_floating_frames` 就会按浮动修复规则把它夹进视口（票 24 裁决的 `clamped_to_viewport`）。而现有测试断言的是**原始**离屏帧 `(-400,-300..-100,-100)` 原样成为 `DesiredWindowFrame`。即：加 `set_floating_frame` 会让"脚本可以把浮动窗口放到屏幕外"变成"脚本设的帧会被夹回屏幕内"。

这是**行为可见的取舍**，需用户裁决：

1. **`SetFrame` 陈述意图**，接受越界被夹取——与其他浮动编辑一致，且让适配器的 `desired` 写入可以真正摘掉（裁决 4 达成）。代价：脚本不再能把浮动窗口放到屏幕外；该测试的期望值需按新语义改写。
2. **保持 SetFrame 现状**，适配器的 `desired` 写入继续保留——裁决 4 无法完成，`DesiredWindowFrame` 继续兼两职。
3. **让 `SetFrame` 陈述意图但跳过修复**（意图保原始帧，只有显示层夹取）——语义分裂，需引入"不修复的意图"概念，与票 24 的裁决冲突。

（倾向：1。它与既定的浮动几何模型一致，并且是摘掉适配器写入的唯一途径。）

## 机制查明（2026-10-02，协调者实测）

**结论：那 5 个测试的根因不在 `moving_frame` 的读取来源，而在浮动意图的「种子」。**

### 因果链（逐环有 trace 证据）

1. 浮动窗口第一次进入管线时，`derive_floating_frames` 给它播下初始意图
   （`floating_geometry.rs:194`）：

   ```rust
   let frame = desired.map_or_else(|| frame_at(position.0, bounds.0), |desired| desired.0);
   ```

   **优先取 `DesiredWindowFrame`**，取不到才退回 `Position`/`Bounds`。

2. 实测（broken 配置，即去掉适配器的 `desired` 写入）：

   ```
   SEED: from_desired=true  seeded=(400,20..800,768)  pos=(432,52)  bounds=(400,598)
   ```

   即：此刻 `desired` 是**平铺满高**几何 `(400,20..800,768)`，而 `Position`/`Bounds` 是真正的浮动几何 `(432,52..832,650)`。种子取了错的那个（优先项）。

3. 同一帧内 `derive_floating_frames` 把种子写进 `Position`/`Bounds`
   （`if position.0 != frame.min { position.0 = frame.min; }`），
   于是浮动窗口的几何被改成满高。

4. 随后的浮动移动命令：

   ```
   CMD: floating move frame=(400,20..800,768) delta=(0,20) origin=(400,40) target=(400,20..800,768)
   ```

   `target == frame`——窗口满高，往南移动被 `clamp_origin_to_viewport` 钳成**原地不动**，意图因此不变。

5. 测试断言意图位移了 `step`（`left: 20, right: 40`）→ 红。

### 对选项判定

- **选项 2 不可行。** 它的前提是"问题出在 `moving_frame` 读 `DesiredWindowFrame`"。实测表明问题在**浮动意图的种子**读它；把 `moving_frame` 改读 `Position`/`Bounds` 完全不触及这条链路。
- **选项 1 可行，但只说对了一半。** 新增 `PendingFrame` 能清掉 `DesiredWindowFrame` 的双重身份，但**必须同时修种子的读取来源**——否则种子会从一个仍是"混合值"的字段取数，同样的错位只是换了字段名。
- **更小的可行切口（新发现）**：种子应当取窗口的**真实几何**，即 `ObservedWindowFrame`（或 `Position`/`Bounds`），而不是 `desired`。浮动窗口的"第一份意图"语义上就是"它现在实际在哪"。这一处改动同时让适配器的 `desired` 写入不再承重。

### 未查明的部分（如实记录）

- `desired` 在种子时刻为何是平铺几何（即"是谁在适配器之外写了它"）未追到底。它是直接观测到的事实，但其上游写入者未定位。
- 因此上面第三条是**基于最窄证据提出的切口**，不是已验证的修复。

## 待裁决

1. **新增 `PendingFrame` + 修种子读取来源**：累加基准独立成字段，同时让 `derive_floating_frames` 的种子取真实几何。语义最干净，改动最大。（倾向：是，但见 3。）
2. ~~`moving_frame` 改从 `Position`/`Bounds` 叠加计算~~ → **实测判定不可行**，见上。
3. **只修种子**（`derive_floating_frames` 优先取真实几何而非 `desired`），观察那 5 个测试是否自行转绿，再决定是否还需要 `PendingFrame`。改动最小、可增量验证。（倾向：先做这个，它同时是 1 的前置步骤。）
4. **接受现状**，只把"该字段兼两职"写进 `CONTEXT.md` 与 `window_frame.rs` 文档。（倾向：否。）

## 边界

- 不做：Render/Diff/Present/Write 四层的结构改动（01 票已完成）、`Position`/`Bounds` 整体退役（ADR 0001 已记为临时输入）、浮动几何并入 `DesktopLayout`（属 map 的 Not yet specified）。
- 本票不阻塞 01 票，01 已 resolved 并推送。

## Resolution

用户 2026-10-02 就最后一个缺口选择选项 1：脚本 `SetFrame` 陈述浮动意图，接受越界帧被夹取。实施后裁决 4 完成——`apply_window_frame_requests` 不再写 `DesiredWindowFrame`，该字段的生产写入者只剩派生目标与采纳的观测。见上「已实施：选项 1」。

验证：`cargo test -p spool` 1392 通过 / 0 失败；两套 clippy 与 `cargo fmt --check` 干净。

## 同步（2026-10-06）

03 号票（read-path-consistency）已把 `Windows::moving_frame` 改名为 `target_frame`、`requested_frame` 改名为 `input_frame`，并删除 `Windows::frame`。本文正文里的 `moving_frame` 均为当时的名字，阅读时按新名理解；其"读 `DesiredWindowFrame`"的语义由 `target_frame` 承接。
