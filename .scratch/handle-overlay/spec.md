# 0043：Slot Drag Handle 移回 Overlay + hover 六点 grip

> Status: Accepted. 2026-11-30. 起点票：`.scratch/handle-overlay/`（item #132）。
> 修订 ADR-0038 §4 与 §5/§6 中依赖 §4 的结论（仅对 Slot Drag Handle）；Split Handle 保留在 Underlay。

## 背景与反转理由

ADR-0038 §4 接受「把手沉到 Underlay 后被窗口遮住的像素不可见、不可点」，依据是「把手只在 padding 带/接缝附近出现，正常布局下大部分区域可见」。真机回归推翻了这个前提：

- `RM-INPUT-002`：fixture 把手被 owner 的 Chrome 窗口占据同一矩形后 `BLOCKED`；换 Ghostty 占同一矩形复现——对任意普通层窗口成立，不是单应用特例（`.scratch/layer-model/issues/07-real-machine-acceptance.md`）。
- Slot Drag Handle 挂在聚焦平铺 Slot 顶部 padding 带内（`top_inset` 6pt）。真实布局下这条带通常紧贴上一行窗口底边或整条被盖；#121（underlay 把手被真实窗口盖住）与 #123（全平铺下把手零未覆盖像素、daemon 拒绝 arm）在真实布局下仍成立。
- Split Handle 无此问题（接缝遮挡少），不动。

反转取舍：**Slot Drag Handle 回 Overlay（Floating）**，代价（盖住窗口一小块）用两条新约束压住：hover 才显现 + 把手缩小为六点 grip。

## 决策

### 1. 载体与范围

- Slot Drag Handle 迁回 Overlay 画板（`crates/spool-platform/src/overlay.rs` 的 Floating NSPanel + CALayer），输入随之回到 Overlay input shape。
- **Split Handle 留在 Underlay**，ADR-0038 §2 规则对它继续成立；本票不动它的行为与层级。
- ADR-0038 §2「常驻 → 下面」修订为带**单例豁免**：承载唯一交互入口、实测被系统性遮挡的常驻物可移 Overlay 并以 hover 显现；新增豁免必须新 ADR。

### 2. hover 显现：daemon 侧差集（选型）

可见区域按**屏幕上实际可见部分**计算。两个候选口径：

| 方案 | 结论 | 理由 |
| --- | --- | --- |
| **daemon 侧按窗口可见性算差集** | **选定** | `window_hit_test_order`（`crates/spool-domain/src/ports.rs:248`，实现 `crates/spool-platform/src/system_desktop.rs:488`）给出 WindowServer 前后栈序的 on-screen 窗口 `cg_bounds` 列表；从 placement/hit rect 减去所有更高 z 序相交矩形，得可见差集。差集是 `placement × 窗口 rects → rects` 纯函数，确定性测试覆盖；CG bounds 与 native press hit test 同源，不引入第二套窗口几何真值（AX frame 会回显请求值，compositor 才是真值）。 |
| platform 侧按 WindowServer 实时命中 | 否决 | WindowServer 只回答「点归哪个窗口」，把手是 layer 不是窗口，layer 级命中需让 Floating 面板显现前就收全屏指针事件再反查 layer——违背静止时 Overlay 零输入约束；且只能真机验证，可测试性差。 |

差集口径的代价与缓解：枚举是事件时快照，栈变化到重算之间差集可能过时——后果限于 hover 显现早晚一拍，点击正确性不受影响（点击走 input shape + `PointerOrigin::Local` 门）；窗口 appear/disappear/move、layout pass 完成触发重算，不轮询。

语义：指针进入可见差集 → 显现；**差集为空 → 把手在当前布局下正确隐藏**（#123 的失败模式变成合法状态，而非画了点不到）。点击落在本进程 Floating 面板即 `PointerOrigin::Local`（`crates/spool-daemon/src/engine_host/interaction.rs:433`），显现把手可 arm。

### 3. 新样式：六点 grip（常量进 `spool-domain::presentation`）

`SlotDragHandlePresentationSpec` 扩展（grip 常量组替代旧药丸常量 `width`/`height`/`fill_color`/`fill_alpha`；`top_inset` 保留）：

| 常量 | 值 | 说明 |
| --- | --- | --- |
| `dot_count` | (2, 3) | 列 × 行 dot grid |
| `dot_diameter` | 3.0 pt | 单点直径 |
| `dot_spacing` | 4.0 pt | 相邻点中心距（横竖同值） |
| `grip_padding` | 4.0 pt | 点阵外沿到 hit rect 边缘 |
| `hit_size` | 20.0 × 20.0 pt | 命中/hover 判定矩形（大于绘制，保手指容差）；visible-diff 与 input shape 都按它算 |
| `rest_color` | 白 `alpha 0.55` | 常驻（静止）色：白色半透明 |
| `hover_color` | 白 `alpha 0.90` | 指针在可见差集内 |
| `pressed_color` | Accent `alpha 1.0` | 按下态：强调色全不透明（与系统控件按下反馈同构） |
| `corner_radius` | 4.0 pt | hit rect 圆角（hit rect 不绘制） |

三态是颜色插值目标，不引入新状态机：rest → hover 由 pointer enter/leave 驱动；hover → pressed 由 mouse down 驱动；up / drag start 进既有 Slot Drag 手势路径。platform 只按 spec 映射 CALayer 原语，不得硬编码视觉常量。

### 4. 输入语义（ADR-0029 私有 input shape 原样沿用）

- input shape **只在显现时装入该把手 hit rect**（差集后的可见部分）；隐藏时空形状 = 整窗穿透。静止时 Overlay 满足「零可见图层、零输入形状」不变式，`verify_idle_layer_contract` 断言口径随载体修订。
- 被盖像素不进 shape，点击穿透到覆盖窗口——在源头消除 #123 的不可达像素。
- 拖动开始后形状冻结沿用现行 `ShapeState`；拖动中把手保持显现与 pressed 色。

### 5. 显现状态机与防抖（daemon 侧持有，平台层只收声明式指令）

- **防抖**：`enter_delay` ≈80ms（显现前）、`exit_delay` ≈150ms（隐藏前），退出滞后于进入；快速划过不闪烁。延迟是 presentation 常量。
- **手势优先**：Slot Drag / split resize 进行中显现冻结；取消手势（Space 切换、pause）走 `clear_interaction_presentation` → 复位隐藏。
- **替身/动画**：替身（`Normal` 层 Proxy）盖住 placement 时差集自然收缩，全盖则差集空 → 不显现；无特殊分支。
- **Space 切换**：目标 Space 显现复位为隐藏（hover 不跨 Space 记忆）；枚举只含 on-screen 窗口，跨 Space 窗口天然不进差集。
- **多显示器**：placement 属 owner display 的 Space，差集按 `cg_bounds` 相交计算，与拓扑解耦。
- **光标**：#113 的教训——显现把手上的光标按拖动方向给方向光标，实现不得回退。

## 交付切分

三张票见 `issues/`：01 hover 判定与命中区域（差集纯函数 + 状态机）→ 02 把手迁移 Overlay → 03 新样式与交互态。

## 真机风险（实现票各标 `待人工验收`）

1. hover 时序观感（延迟取值、快速划过）；
2. 显现把手在 Floating 层点击开始 Slot Drag；被盖像素点击落到覆盖窗口；
3. 替身覆盖、Space 切换无残留显现、无点击陷阱；
4. grip 三态观感（白 0.55 浅色桌面可见性；不可见改 `rest_color`，常量单一来源）。
