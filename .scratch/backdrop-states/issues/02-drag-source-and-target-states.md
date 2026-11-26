# 02 — 拖动源与拖动目标接管既有拖拽反馈

Status: resolved
Blocked by: 01
Requires: macos-27, accessibility, input-monitoring, visual-observation

Type: task

**解除条件**：owner 回答 spec 的开放问题 2（既有蓝框是否合并）与 3（边框宽度是否统一）。
本票按「合并」实现。

## 目标

拖动 Slot 期间，源槽位、所有候选目标槽位、当前悬停目标用**同一套状态底板**表达：

```lua
backdrop = {
  dragSource       = { background = "none", border = "white" },
  dragTarget       = { background = "none", border = "accent" },
  dragTargetActive = { background = "none", border = "white" },
}
```

旧的 `SlotDragFeedback` 独立轮廓窗口退役，不再出现「两套矩形、两套颜色」。

## 背景

- 手势状态：`SlotDragState`（`crates/spool-domain/src/slot_drag.rs:48-105`），
  源与目标都冻结在手势开始时；`target_at` 已经包含前后遮挡判定（`:133-150`）。
- 反馈列表：`crates/spool-domain/src/slot_drag.rs:156-178`，矩形是**窗口可用区域**
  （`:76`），不是容器矩形。
- 反馈窗口：`crates/spool-platform/src/system_interaction.rs:168-172`、`:569-656`
  （Floating、border-only、`ignoresMouseEvents`），样式常量
  `crates/spool-domain/src/presentation.rs:135-193`。
- 呈现入口：`crates/spool-daemon/src/engine_host/interaction.rs:150-157`（开始）、
  `:442-482`（移动）、`:504,607,651`（清空）。

## 修复

1. **候选状态**（`crates/spool-domain`）：`SlotDragState` 暴露
   「源窗口 / 目标窗口 / 悬停目标窗口」三个 `WindowId` 集合（或沿用现有
   `SlotDragFeedback` 的 `slot` + chain 反查），供优先级函数生成
   `DragSource` / `DragTarget` / `DragTargetActive` 候选。
2. **几何**：面矩形 = 该槽位叶窗口的**容器矩形**（`tree.find_leaf(window_id)` →
   `compute_container_layout`），圆角 = `windowCornerRadius + containerPadding`。
   不改 `target_at` 的命中判定，也不改 `slot_rect` 在命中路径里的用途。
3. **配置**：新增三个状态键；未知子键报错；缺省值保持今天的外观语义
   （源白 3pt、候选 accent 2pt、hover 白 4pt，圆角统一为容器圆角）。
4. **daemon**：`begin_slot_drag_at` / `update_pointer_drag` / 三处取消与结束时改为
   重算底板面（调用 `present_backdrop()`），而不是
   `interaction.present_slot_drag_feedback(...)`。
5. **退役**：删除 `SlotDragFeedback`、`SlotDragFeedbackKind`、
   `InteractionPresenting::present_slot_drag_feedback`、
   `SystemInteraction::slot_drag_feedback` 与 `SlotDragFeedbackWindow`；
   `SlotDragSourcePresentationSpec` / `SlotDragTargetPresentationSpec` 折叠进
   `BackdropStyle`。`InteractionPresentationSpec` 只剩把手相关字段。
6. **生命周期**：拖动结束只撤销面（`orderOut`），保留每个 `Window(WindowId)` key 的窗口实例，
   下次拖动复用；Space 切换不销毁（ADR-0028）。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-config
cargo test -p spool-platform
cargo test -p spool-daemon
```

覆盖：

- 开始拖动：源窗口得到 `DragSource`、每个候选目标得到 `DragTarget`、悬停目标得到
  `DragTargetActive`；源槽位不出现在目标集合里。
- 优先级：源窗口同时也是焦点窗口时**只有一块面**，状态是 `DragSource`。
- 悬停切换只改变目标面的状态，不新建窗口。
- 结束 / 取消 / Space 变化 / 显示器变化 / 源窗口消失：面全部撤销，把手与光标行为不变。
- Floating、ignored、跨 Space 窗口不产生面。
- 零窗口写入、零 Dirty Mark、零额外 reconcile（沿用现有可能断言）。
- 旧反馈类型与平台窗口已删除（编译期即证明，不留死代码）。

## 真机验收

1. 按住 Slot Drag Handle 后，源与所有目标槽位出现状态轮廓，轮廓位于容器 padding 带、
   不压住窗口内容。 `待人工验收`
2. 悬停目标与其它候选目标在颜色上可区分，移动指针时切换即时。 `待人工验收`
3. 松手或取消后轮廓立即消失，无残留窗口。 `待人工验收`
4. 普通原生窗口/内容拖动不出现任何 Spool 轮廓（`RM-VISUAL-004` 行为不变）。 `待人工验收`

## 边界

- 不改提交语义（只交换源/目标 Slot 内容）、不改落点判定、不改 Focus Owner 跟随规则。
- 不改变 Slot Drag Handle 的几何、光标与常驻窗口模型。
- 不改原生拖动隔离（`.scratch/drag-to-slot/spec.md`）。

## Answer

已实现（w-implement）。

- `SlotDragState` 增加 `targets()` / `target_windows()` / `window_at(Point)`；
  `SlotDragFeedback`、`SlotDragFeedbackKind`、`InteractionPresenting::present_slot_drag_feedback`、
  平台 `SlotDragFeedbackWindow` 与 `SlotDragSource/TargetPresentationSpec` 全部删除。
- daemon 记录 `slot_drag_hover: Option<WindowId>`，`present_backdrop` 由源窗口、候选目标窗口与
  悬停窗口组装 `BackdropCandidates`；开始 / 悬停变化 / 结束 / 取消 / 生命周期中断都重算底板面。
- 拖动面几何 = 该槽位叶窗口的容器矩形，圆角 = `windowCornerRadius + containerPadding`，
  层级 `BelowNormal(1)`；源/候选/悬停的默认色与宽度沿用 3/2/4pt 与 0.92/0.58/1.0。
- 配置新增 `dragSource` / `dragTarget` / `dragTargetActive`；`default.lua` 同步。
- 术语与行为同步：`docs/agents/command-flow.md`、`GLOSSARY.md` 不再描述「Slot Drag feedback 窗口」。

评审（w-code-review）发现并已修复：probe 仍以 `slot_drag_feedback_*` 命名与旧文案描述新实现
（改名 `verify_slot_drag_backdrop_contract` 并增加「hover 换目标复用同一批窗口」断言）；
`command-flow.md` 同节混用 feedback/backdrop 两套词表；`window_at` 接受无意义的
`Option<Point>`（改为 `Point`）；`target_rects()` 返回匿名元组且仅测试使用（改为
`targets()` 返回 `&SlotDragTarget`）；拖动状态集合在两处重复枚举（加
`BackdropState::is_drag()`）；`from_config` 六个平行赋值（改为按状态循环）；
补了「树外目标不产生面」的领域测试。规格轴指出「悬停切换不新建窗口」缺少确定性证据：
现由 probe 的复用断言覆盖（真机执行时验证）。

验证：

```shell
cargo test -p spool-domain    # 199 passed
cargo test -p spool-config    # 31 passed
cargo test -p spool-platform  # 73 + 16 passed
cargo test -p spool-daemon    # 275 passed
cargo check -p spool-platform --bins
cargo clippy -p spool-domain -p spool-config -p spool-platform -p spool-daemon --all-targets
```

真机项保持 `待人工验收`。

## Comments

- 2026-11-24 scope 调整（owner）：拖动源/目标的**轮廓**迁到 Floating overlay（T 层，
  overlay 阶段 1），backdrop 对 `dragSource` / `dragTarget` / `dragTargetActive` 只保留
  padding 带里的 `background`，不再画边框。配置保留三个状态的 `border` 字段供 overlay
  消费，backdrop 的 `from_config` 不读取它们；默认 `background = "none"`，因此这三态在
  backdrop 侧默认不产生面，轮廓要等 overlay 阶段。已在 spec §4、ADR-0029、README 与
  GLOSSARY 写明归属；对应代码调整随 03 票提交（`BackdropPresentationSpec` 的三态
  border/width 归零，测试在 host 配置里显式打开拖动底色）。
