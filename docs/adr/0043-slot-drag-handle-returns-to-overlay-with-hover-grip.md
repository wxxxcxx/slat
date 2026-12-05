# Slot Drag Handle 回到 Overlay：hover 显现与六点 grip

> Status: Accepted. 2026-11-30.
> 修订：ADR-0038 §4（接受把手被遮挡）与 §5/§6 中依赖 §4 的结论；ADR-0028 的生命周期原则保留但载体再次变更。
> 修订（几何与显现节奏）：§3 的 hit rect 由 20×20 改为 36×10 的横向 3×2 grip，placement 从「骑聚焦 Slot 右边缘」改为「指针悬停的平铺 Slot 顶边正上方外侧、水平居中」（压入 Slot 内容 0px，窄间隙自适应压缩）；§5 的 enter delay 由 ≈80ms 改为 0ms，exit delay 保持 150ms。见 `.scratch/slot-drag-handle-top-center/spec.md`。
> 修订（ticket 142，实测纠正两处落地偏差）：placement 的来源由「聚焦 Slot」改为「指针悬停的平铺 Slot」（§2、§5）；rest 态不再绘制——未 `revealed` 时把手图层隐藏，`rest_color` 只作为颜色插值的起点保留（§1 的「hover 才显现」此前被实现成常驻绘制 + 仅 input shape 跟随 hover，与本节矛盾，已按本节改正）。
> 修订（2026-12-05，ADR-0045）：§1 的「Split Handle 留在 Underlay」被反转——Split Divider 与 Slot Drag Handle 同住 Overlay；§1 末尾「该豁免目前只有 Slot Drag Handle 一例」的单例裁定改为按三条判据开放（不做手势时不可见、不可点、Underlay 上可达像素被系统性夺走），该豁免仍只覆盖这两类把手，backdrop band 不在内。§4 的「显现才可点、形状只含把手像素」推广为对 Overlay 上所有显现中的成员成立，形状是各成员 `visible_rects` 的并集。
> 保留：ADR-0021、ADR-0023、ADR-0024、ADR-0025、ADR-0027、ADR-0029、ADR-0031。
> 起点票：`.scratch/handle-overlay/`（item #132）。

ADR-0038 把 Split Handle 与 Slot Drag Handle 从 Floating Overlay 沉到 Underlay（`BelowNormal(1)`），换来分层规则统一，并明确接受「把手被普通窗口遮挡即不可见、不可点」（§4）。真机回归否定了这个接受：

- `RM-INPUT-002`：fixture 把手被 owner 的 Chrome 窗口占据同一矩形后 `BLOCKED`；换成 Ghostty 占据同一矩形复现，证明这是对任意普通层窗口成立的限制（`.scratch/layer-model/issues/07-real-machine-acceptance.md`）。
- 正常布局下，Slot Drag Handle 挂在 Slot 顶部 padding 带内（当时由 `top_inset` 6pt 定位，定义在今日的 `crates/spool-domain/src/presentation/`；该常量已在 §3 随顶部外侧几何删除），这条带通常紧贴上一行窗口的底边或直接被窗口覆盖；ADR-0038 假设的「把手只在 padding 带/接缝附近出现，大部分区域可见」在真实布局下不成立——padding 带要么太窄，要么整条被盖。#121（Underlay 把手被真实窗口盖住）与 #123（全平铺下把手零未覆盖像素，daemon 拒绝 arm）踩的就是这个坑。

结论：**Slot Drag Handle 必须回到 Overlay（`Floating`）**。代价是把手会盖住窗口内容的一小块，本文用两条新约束压住这个代价：**hover 才显现**（平时隐藏，可见区域按真实遮挡计算）与**把手缩小成六点 grip**（视觉占用远小于旧的 24×18 药丸）。

## 决策

### 1. Split Handle 不动，Slot Drag Handle 单独回 Overlay

- **Slot Drag Handle**：移回 Overlay 画板（Floating），作为其中的 `CALayer`；输入随之回到 Overlay 的 input shape。
- **Split Handle**：留在 Underlay。它在两容器接缝上，接缝处被窗口覆盖的像素占比远小于 Slot 顶部的 padding 带，且它已经按 ADR-0022 跟随 Visible Space；实测未出现「点不到」的报告。把它一并搬回会让 Overlay 重新变成常驻把手画板，ADR-0038 §2 的「常驻 → 下面」规则对它继续成立。

这条规则被修订为：**常驻物放 Underlay，但「承载唯一交互入口的常驻物」如果实测在正常布局下被系统性遮挡，允许移到 Overlay 并以 hover 显现换取常驻感。** 该豁免目前只有 Slot Drag Handle 一例；新增豁免必须走新的 ADR，不在实现票里随手扩大。

> **2026-12-05 修订（ADR-0045）**：Split Handle 也已迁到 Overlay，成为第二例。豁免从此按三条判据判定（不做手势时不可见、不做手势时不可点、Underlay 上可达像素被别的窗口或窗口的输入边缘系统性夺走），三条同时满足即可迁移，不必再逐控件点名；判据与 Split Divider 的落地细节见 `docs/adr/0045-split-divider-moves-to-overlay-with-visible-shape.md`。backdrop band 不满足第二条与第三条，继续留在 Underlay。

### 2. hover 显现：可见区域按真实遮挡计算

把手平时不显示；指针进入「该把手的可见区域」时显现，离开后隐藏。「不显示」指图层隐藏，不是「用 rest 色画着但不可点」——后者在实测中被用户直接观察到为「红色/白色小点常驻」，见 ticket 142。

把手的归属跟着指针走：指针所在的平铺窗口就是 placement 的 source Slot，**不是**焦点所在的 Slot。指向非焦点窗口时该窗口的把手显现且可起拖，焦点不动（ticket 142）。指针落在浮窗、其他进程窗口或任何非平铺窗口上时，不显示任何 Slot Drag Handle——判定依据是 WindowServer 命中栈里最前的那个非本进程窗口：它是平铺 leaf 才轮到该 Slot 的把手，否则一律不显示（浮窗即使几何上盖在 Slot 内也一样，见 ticket 142）。指针落在空桌面（最前窗口不是本 Space 的任何 leaf）时仍保留上一个悬停目标，让 150ms 退出防抖在原处跑完，而不是让把手跳到聚焦 Slot。**可见区域 = placement 矩形减去所有 z 序更高的窗口与面板在该矩形上实际占用的部分**——不是「指针在 placement 矩形内」就算 hover。

owner 给出两种口径，本文选定 **daemon 侧差集**：

- **准入判定用的是「最前窗口是不是这个 leaf」，差集只决定一个已准入的把手还剩多少像素。** 两者不混用：差集从不让浮窗上的指针显现把手（ticket 142 实测到的「把手盖在浮窗上、还能点」就是这么来的）。
- **选定：daemon 按窗口可见性算 hit rect。** daemon 在 placement 变化或窗口栈变化时，用 `WindowReading::window_hit_test_order`（`crates/spool-domain/src/ports.rs:248`；实现 `crates/spool-platform/src/system_desktop.rs:488`，CoreGraphics `OptionOnScreenOnly` 枚举，顺序即 WindowServer 前后栈序）取 z 序窗口列表，从 placement 矩形里减去所有 `cg_bounds` 与之相交且在把手之上的窗口 rect，得到可见差集。指针进入差集 → 显现；差集为空 → 该把手在当前布局下不可 hover（等价于 #123 的失败模式，但语义是「正确隐藏」而不是「把手画了点不到」）。
- **否决：platform 侧按 WindowServer 实时命中判定。** 理论上更准（命中判定与窗口系统一致），但把手是 layer 不是窗口，WindowServer 只回答「这个点归哪个窗口」，不回答「这个点在 Spool 面板的哪个 layer 上」；要拿到 layer 级答案就得让整个 Floating 面板参与命中再反查 layer——这等于把手显现前就要让面板收全屏指针事件，与静止时 Overlay 零输入的约束冲突。此外该路径只能在真机上验证，可测试性差。

差集方案的取舍：

- **可测试**：差集是 `placement × 窗口 rect 列表 → rect 列表` 的纯函数，确定性测试足以覆盖；真机只需确认观感。
- **数据可能滞后**：`window_hit_test_order` 是事件时的枚举快照，窗口栈变化到下一次重算之间差集可能过时。后果被限制为「hover 显现时机略早/略晚一拍」，不产生点击错误——点击仍走 input shape + `PointerOrigin::Local` 门（见 §4），旧数据最多让一个已被盖住的把手多显示一瞬。窗口栈变化的信号（窗口 appear/disappear/move 事件、layout pass 完成）触发重算，不做定时轮询。
- **CG bounds 口径**：与 native press hit test 用同一份枚举、同一份 `cg_bounds`，避免两套窗口几何真值（仓库已有判例：AX frame 会回显请求值，CG bounds 才是 compositor 真值——ADR-0034/恢复判据）。

### 3. 新样式：六点 grip，三个交互态

把手从 24×18 药丸改为**六点 grip**（2 列 × 3 行 dot grid），全部视觉常量进 `spool-domain::presentation`，落在 `SlotDragHandlePresentationSpec` 的扩展上（platform 只按 spec 映射 AppKit/CALayer 原语，不得硬编码）：

| 常量 | 值 | 说明 |
| --- | --- | --- |
| `dot_count` | (2, 3) | 列 × 行；grip 总形状 ≈ 正方形 |
| `dot_diameter` | 3.0 pt | 单点直径 |
| `dot_spacing` | 4.0 pt | 相邻点中心距（横竖同值） |
| `grip_padding` | 4.0 pt | 点阵外沿到 hit rect 边缘 |
| `hit_size` | 20.0 × 20.0 pt | 命中/hover 判定矩形；含 padding，保证手指容差 |
| `rest_color` | 白 `alpha 0.55` | 颜色插值起点（把手隐藏时不绘制，故不构成「常驻」外观） |
| `hover_color` | 白 `alpha 0.90` | 指针在可见差集内 |
| `pressed_color` | Accent `alpha 1.0` | 按下态：换强调色 + 全不透明，与系统控件按下反馈同构 |
| `corner_radius` | 4.0 pt（hit rect） | hit rect 自身不绘制，只用于形状/命中 |

- 三个态是 `SlotDragHandlePresentationSpec` 上的**颜色插值目标**，不引入新状态机：rest → hover 由 pointer enter/leave 驱动，hover → pressed 由 mouse down 驱动，mouse up / drag start 后进入既有 Slot Drag 手势路径。
- 显隐与颜色是两件事：图层只在 `revealed` 为真时可见（`crates/spool-platform/src/overlay/window.rs` 的 `slot_handle_layer_visible`），`rest_color` 只在插值的第一帧被用到。
- 旧常量 `width` / `height` / `fill_color` / `fill_alpha`（药丸）被 grip 常量组替代；`top_inset` 随「顶部外侧居中」几何（`.scratch/slot-drag-handle-top-center/spec.md`）失去意义，Ticket 02 已从 `SlotDragHandlePresentationSpec` 删除——placement 不再消费它。
- hit rect（20×20）大于可见绘制（约 14×14 点阵），visible-diff 与 input shape 都按 hit rect 计算；绘制层居中。

### 4. 输入语义：显现才可点，形状只含把手像素

- Overlay 面板的 input shape（ADR-0029 的私有形状语义不变）**只在成员显现时**装入该成员的 hit rect；隐藏时空形状 = 整窗穿透。静止时（无手势、无显现）Overlay 仍满足 ADR-0038 的「零可见图层、零输入形状」不变式。
- **ADR-0045 推广**：同一块 Overlay 上的多个可交互成员（Slot Drag Handle 与 Split Divider）共用一个形状，装入的是各自 `visible_rects` 的**并集**，只经 `OverlayWindow::install_input_shape` 一条路径安装；任一成员撤回只缩小并集，不会抹掉另一个成员的可点像素。
- 显现中的 hit rect 是**差集后的可见区域**而不是整个 placement 矩形：被盖住的那部分像素不进 input shape，点击穿透到盖住它的窗口。这把 #123 的「daemon 拒绝 arm」修复在源头——形状里根本没有不可达像素。
- 拖动开始后的形状冻结沿用现行 `ShapeState` 语义（mouse down 时冻结，mouse up 重算）；拖动中把手保持显现与 pressed 色。
- **`PointerOrigin::Local` 门保持不变**：点击落在本进程 Floating 面板上本身就是 Local（`crates/spool-daemon/src/engine_host/interaction.rs:433`），所以显现的把手可 arm；这替代了 Underlay 时代「Local = 落在 Underlay 上」的等价判断。确定性断言「把手矩形外、被盖像素穿透」由 shape 纯函数 + 差集纯函数共同承担。

### 5. 显现状态机与防抖

- **enter/leave 防抖**：指针跨越差集边界用 `enter_delay`（0ms，已由文首修订行从 ≈80ms 改为 0ms）+ `exit_delay`（隐藏前延迟 150ms，且退出滞后于进入），快速划过不闪烁；两个延迟是 presentation 常量，不是魔数。延迟实现走 daemon 侧显现裁决（平台层不持有定时状态）。
- **手势优先**：Slot Drag / Split resize 进行中显现状态冻结（不因指针划出而隐藏）；手势取消（Space 切换、pause）走既有 `clear_interaction_presentation` → 显现复位为隐藏。
- **替身/动画期间**：替身（Proxy，`Normal` 层）盖住 placement 时，差集自然收缩替身像素；替身完全盖住则差集为空 → 不显现。无需替身感知的特殊分支。
- **Space 切换**：切换瞬间显现在目标 Space 复位为隐藏（hover 是指针事实，不跨 Space 记忆）；`window_hit_test_order` 只枚举 on-screen 窗口，跨 Space 窗口天然不进差集。
- **hover 目标切换**：指针从窗口 A 移入窗口 B 时立即重新解析 hover 目标，A 的 hover 上下文作废、B 的把手按 B 的几何重新显现；离开所有平铺窗口后仍需等 `exit_delay`（150ms）才隐藏，避免掠过窗口边缘时闪烁（ticket 142）。
- **多显示器**：placement 属于 owner display 的 Space；差集只减 `cg_bounds` 与 hit rect 相交的窗口，与显示器拓扑解耦（缺第二台显示器时差集退化为单屏情形，不是错误）。

## 与既有 ADR / 术语的关系

| 对象 | 影响 |
| --- | --- |
| ADR-0038 §4（接受把手被遮挡） | **对 Slot Drag Handle 反转**：不再接受系统性遮挡；§4 对 Split Handle 继续成立（**ADR-0045 又把它一并反转**）。 |
| ADR-0038 §2（常驻 → 下面） | **修订为带豁免**（§1），豁免需 ADR（**ADR-0045 把单例改为三条判据**）。 |
| ADR-0028（把手窗口常驻、macOS 管显隐） | 生命周期原则**保留**；载体从 Underlay 面板变回 Overlay 面板的 layer。「常驻」含义弱化为「placement 派生与 Space 键控常驻」，可见性由 hover 控制。 |
| ADR-0029（Backdrop 状态指示器 / input shape 语义） | 私有形状语义**原样沿用**，只是载体回到 Floating 窗口（#05 票已验证 SLSSetWindowEventShape 不假设层级）。 |
| ADR-0022（Split Handle 跟随 Visible Space） | **保留**，Split Handle 不迁回；**ADR-0045 之后它仍跟随 Visible Space，只是载体换成 Overlay**。 |
| GLOSSARY `Slot Drag Handle` / `Interaction Overlay` / `Input Shape` | 实现票落地时同步：把手承载回到 Overlay、显隐由 hover 控制、形状 = 差集后 hit rect。ADR-0038 已把这些条目标记为「后续票必须同步」。 |

## 后果

### 代码接缝（票的依据，不在此展开实现）

- 绘制与输入迁回：`UnderlayPanel` 的 slot 成员（`crates/spool-platform/src/underlay.rs:544` `update_slot_drag_handle_for_space`、`:575` `update_slot_drag_handle`、HandlePlan 的 slot 字段）回到 `OverlayWindow` 的 layer 注册表；Split Handle 相关入口留在 Underlay。
  - **ADR-0045 已改动这条**：Split Divider 的入口也路由到 Overlay（`crates/spool-daemon/src/level_dispatch.rs::update_split_handles_for_space`），Underlay 只剩 backdrop band，`HandlePlan` 与 `handle_z` 已删除。
- 差集计算：新纯函数落在 `spool-domain`（输入 placement + 窗口 rect 列表，输出可见 rect），daemon 在 placement 变化与窗口栈事件处调用；`window_hit_test_order` 已具备（ADR-0038 时代为 native press 建立）。
- 样式常量：`SlotDragHandlePresentationSpec` 扩展为 grip 常量组（§3 表），`presentation.rs` 是唯一来源。
- hover 状态机：daemon 侧，驱动 Overlay 的显隐与颜色态；平台层只接收「显现/隐藏/颜色态 + shape rects」这类声明式指令。
- Overlay 静止不变式（ADR-0038 §2 后果 2）保持：把手隐藏时空 shape 穿透，`verify_idle_layer_contract` 的断言口径随载体修订。

### 不做

- 不动 Split Handle 的现状行为与层级。
- 不为替身、全平铺、Stage Manager 写显式分支——差集与空差集语义统一覆盖。
- 不改 Slot Drag 手势本身（ADR-0020/ADR-0018 的语义不变）；#113（把手光标方向）的教训在此适用：显现把手上的光标仍按拖动方向给方向光标，实现票不得回退。

### 真机风险

确定性测试覆盖差集纯函数、shape 语义与显现状态机；以下必须真机确认（实现票标 `待人工验收`）：

1. hover 显现的时序观感（延迟取值是否自然、快速划过是否闪烁）；
2. 显现把手在 Floating 层上的点击确实开始 Slot Drag，被盖像素点击确实落到覆盖窗口；
3. 替身覆盖、Space 切换期间无残留显现、无点击陷阱；
4. grip 三态颜色的实际观感（白 0.55 在浅色桌面上是否可见——不可见则调 `rest_color`，常量单一来源好改）。
