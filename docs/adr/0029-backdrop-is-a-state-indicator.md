# Backdrop 是状态指示器：一个窗口至多一块底板

> Status: Accepted. 2026-11-24.

「backdrop」原本只有一个语义：聚焦气泡底板（决策前位于 `spool-domain/src/focus.rs` 与
`spool-platform/src/focus_backdrop.rs`，本变更把两者迁到 `backdrop.rs`）。
拖动反馈走的是另一套窗口与另一套矩形（`SlotDragFeedback`，用窗口可用区域，
`crates/spool-domain/src/slot_drag.rs:156-178`），拖动 Split Handle 与 Maximize 则完全没有
常驻提示。同一种「Spool 认为现在重要的是什么」被拆成了三套表达。

决定把 backdrop 升级成**状态指示器**：

- 五个状态：`focus`、`dragSource`、`dragTarget`（含 `dragTargetActive`）、
  `splitResize`、`maximized`。
- 一个平铺窗口在任意时刻**至多一块底板面**。面按稳定 key 去重
  （`Window(WindowId)` 或单例 `SplitResize`），因为 Spine Tree 每趟重建、`NodeId` 不稳定，
  用 `NodeId` 当 key 会让窗口每趟销毁重建。
- 状态冲突用**一维优先级**解决：
  `dragTargetActive > dragTarget > dragSource > splitResize > maximized > focus`。
  正在进行的直接操纵压过派生状态；焦点永远兜底。
- 几何继续遵守 ADR-0027：面矩形 = 叶容器的**容器矩形**（`compute_container_layout`），
  `splitResize` 用 Split 的**父容器矩形**（子容器矩形之并恒等于它）。不引入第二套矩形。
- 配置只暴露每个状态的 `background` 与 `border` 两个字符串（`"none"`、`#RRGGBB[AA]`、
  语义名 `white` / `label` / `accent`）。宽度与圆角不是配置项。默认值逐像素复现今天的
  焦点底板：白色 1pt、无额外底色、HudWindow 材质、`BelowNormal(1)`。
- 状态被整体关掉时（两个颜色都是 `none`）优先级**下沉**到下一个适用状态，
  而不是让整圈 padding 带空掉。

## 已拍板的取值（2026-11-24）

owner 逐条确认了 `.scratch/backdrop-states/spec.md` 的开放问题：

- **优先级**按 `dragTargetActive > dragTarget > dragSource > splitResize > maximized > focus`。
- **拖动轮廓与底板分层**（2026-11-24 调整）：拖动源/目标/悬停的轮廓由 Floating overlay
  （T 层，窗口之上）绘制，backdrop 只保留 padding 带里的背景色，不画轮廓。配置里的
  `border` 字段保留给 overlay 消费。旧的目标轮廓因此从窗口可用区边缘移到容器边缘的
  变化由 overlay 阶段决定，不由本 ADR 的 backdrop 负责。
- **边框宽度保留各状态的现有值**（focus 1 / splitResize 1 / maximized 1pt；拖动三态的
  3/2/4pt 归 overlay），不做成统一单值，也不进配置。
- **拖动目标拆成 `dragTarget`（候选）与 `dragTargetActive`（悬停）两个配置项**，
  否则「松手落在哪个槽位」失去提示。
- **默认色**：`splitResize` = accent 半透明填充（语义色作背景时固定 12% alpha）+
  accent 边框；`maximized` = accent 边框、无填充。两者靠填充区分，不引入新色相。
- **最大化画在窗口之上**（Floating、纯边框、`windowCornerRadius`）已确认。
- **浮动焦点不画底板**，保持现状。

## 为什么最大化是唯一例外

`apply_maximize_layout` 把目标窗口直接写到 `display.visible_frame`
（`crates/spool-domain/src/layout.rs:879`），它会完整盖住自己那圈的容器矩形。
一块 `BelowNormal` 的底板放在容器矩形上会被这扇窗口**完全遮住**，用户什么也看不到。
所以 `maximized` 面画在窗口**之上**：Floating、纯边框、`ignoresMouseEvents`、矩形取窗口
实际 frame、圆角取 `windowCornerRadius`（没有 padding 带可借）。

这是本设计唯一一处不按容器矩形画的地方。把最大化也硬塞进 padding 带，等于让最需要提示的
状态彻底不可见。

## 考虑过的方案

- **每个窗口常驻一圈状态边框**：否决。owner 明确要的是「状态提示」，不是给每个窗口加装饰；
  常驻边框会和窗口内容、壁纸、其他应用的视觉语言打架，也失去「只在需要时出现」的信息量。
- **五种状态各建一套 overlay 系统（保留现有 Slot Drag 反馈）**：否决。会同时存在
  「窗口可用区矩形」和「容器矩形」两套轮廓、两套颜色来源；同一圈 padding 带上可能叠两色。
- **保留既有蓝框、backdrop 只负责焦点**：否决。那正是现在的问题——用户看到两个互不相干的
  视觉系统在描述同一件事（槽位状态）。合并代价（轮廓外扩到容器边缘、圆角统一）写进 spec
  的开放问题，由 owner 拍板。
- **用 `NodeId` 作为底板面的 key**：否决。Spine Tree 每趟布局重建，`NodeId` 不稳定，
  逐帧销毁/创建 AppKit 窗口是 ADR-0028 明确要消除的那类抖动。
- **给边框宽度/圆角也开配置**：否决。owner 已定「每状态两个颜色字段」；颜色以外的常量
  留在 `spool-domain::presentation`，避免配置面膨胀成主题系统。
- **把最大化面也放在 `BelowNormal`**：否决。见上，会被最大化窗口完全遮住。
- **把浮动焦点的窗口 frame 外扩 padding 当底板**：否决。浮动窗口的 frame 不是容器矩形，
  外扩等于新造一套几何，违反 ADR-0027。

## 后果

- `FocusBackdropPresentationSpec` / `FocusBackdropPresenting` 演进为
  `BackdropPresentationSpec` / `BackdropPresenting`，一次提交一组面而不是一个 placement；
  平台侧从「每 Space 一个窗口」变成「每 `(Space, key)` 一个窗口」，生命周期沿用 ADR-0028
  （Space 切换不 `orderOut`，按 Known Space 集合退休）。
- 所有既有 `present_focus_backdrop()` 调用点语义不变，仍是「重新计算当前可见 Space 的底板」。
- `SlotDragFeedback` / `SlotDragFeedbackKind` 与 `InteractionPresenting::present_slot_drag_feedback`
  在 02 票里退役（若 owner 选择合并）。
- 拖动反馈的轮廓从窗口可用区外移到容器矩形，圆角统一；焦点底板默认外观逐像素不变。
- 三种拖动状态与 `splitResize` 都画在 `BelowNormal(1)`，只有 `maximized` 用 Floating。
  backdrop 的拖动状态只有可选的 padding 带底色，轮廓由 Floating overlay 绘制；两者
  共用 `backdrop` 配置表，但只有 overlay 读取 `border`。
- 新增真机视觉 case（建议 `RM-VISUAL-005`），必须随产生新证据的 runtime commit 登记。

## Amendment（2026-12-06：`focus` 状态退役，焦点视觉改由 Overlay 焦点环承担）

item #150（owner 三轮拍板，决策正文 `.scratch/focus-truth-monocle/spec.md`）修订本文的状态集合：**退役 `focus` 状态，backdrop 与 Underlay 都不退役**。本文开头「五个状态」「优先级链」「配置只暴露每状态两个颜色」三段中凡含 `focus` 的部分由本节取代，其余结论（一窗口至多一块底板面、稳定 key 去重、几何沿用 ADR-0027、配置只有 `background` / `border`）继续有效。

裁决：

1. **状态集合变为四态**：`dragSource`、`dragTarget`（含悬停态 `dragTargetActive`）、`splitResize`、`maximized`。这四态的几何、层级、颜色来源与边框宽度全部不变；三个拖动态的轮廓仍由 Floating overlay 绘制，backdrop 只画 padding 带底色。
2. **优先级链缩短为** `dragTargetActive > dragTarget > dragSource > splitResize > maximized`。「两个颜色都关掉时下沉到下一个适用状态」的规则不变——现在链尾是 `maximized`，没有兜底状态，所有状态都不成立时该窗口没有底板面。
3. **焦点不再拥有底板面**。Underlay 不再为焦点建层，焦点也不参与「哪个状态胜出」的判定。理由不是省一层，而是焦点视觉换了载体：它要能对**跨窗口的每一次焦点变化**做一次淡出过渡，而常驻底板做不到过渡（切窗只是把同一块面板搬过去）。
4. **焦点视觉改由 Interaction Overlay 的焦点环承担**（ADR-0038 同日 Amendment）：平铺窗口与浮动窗口走同一条路径，因此**浮动焦点不再是没有焦点视觉的盲区**——这是本文 2026-11-24「浮动焦点不画底板，保持现状」那条结论的例外来源，该结论现在只表示「浮动窗口没有底板面」，不再表示「浮动焦点没有视觉」。
5. **配置面**：`focus` 的 `background` / `border` 键（`backdrop.focus`）随状态退役删除；焦点环有独立的 `focusRing` 段（开关、颜色、时长）。旧配置里残留的 `backdrop.focus` 走「未知键只警告」路径（新词条 **Unknown Config Key**），不使配置失效。

后果：

- 底板子系统不再持有任何焦点状态或焦点样式，也不再需要与焦点同步；`maximized` 的 ring 几何（ADR-0038 §6）不受影响。
- 「一个窗口在任意时刻至多一块底板面」仍然成立，只是可选状态少了一个；焦点窗口在无其他状态时没有底板面，靠焦点环表达。
- 真机观感随即变化：浮动窗口第一次有焦点视觉，平铺窗口的常态焦点提示从常驻底板换成一次淡出过渡。这两项随实现票登记为 `待人工验收`，确定性图层断言不能替代。

一致性：GLOSSARY「Backdrop」「Backdrop State」「Container Rect」已去掉 `focus` 与焦点兜底表述，「Focus Backdrop（聚焦气泡底板）」词条删除，「Focus Ring（焦点发光环）」新增；ADR-0038 同日 Amendment 记录焦点环的层级与静止态判据。

## Amendment（2026-12-19：`maximized` 醒目边框与单窗口平铺几何一致）

`.scratch/window-maximize/spec.md` §2.3 与 Ticket 02 强化了 `maximized` 状态的视觉与几何，取代本文 2026-11-24 的「`maximized` 1pt」取值：

1. **边框与发光 token**：`spool-domain::presentation` 的 `BackdropStateStyle` / `BackdropStyle` 新增 `glow_radius` / `glow_opacity`；`maximized` 默认使用 `Accent` 颜色、`0.95` 不透明度、`4.0pt` 边框宽度、`12.0pt` 发光半径与 `0.6` 发光不透明度，`background` 仍为 `none`。平台 Underlay 将 token 映射为 `CALayer` 边框与 `shadowColor`/`shadowOpacity`/`shadowRadius`，并把面板 frame 按发光半径外扩以免裁掉光晕；发光参数即后续升级为流光环动画的扩展点。
2. **最大化几何**：`maximize_target_rect` 不再用 `space_padding.largest_inset()` 四边等距内缩，而是严格复用单窗口平铺几何：先按四边各自的 `space_padding` 内缩，再按 `container_padding` 内缩；受限窗口的居中区域也基于该 inset 矩形。边框 band 矩形为最大化目标外扩最多 `border_width`（不越过 `visible_frame`），使描边贴合目标窗口并完整落在 padding 环内。
3. **配置面不变**：宽度、发光与圆角仍不是配置项；`backdrop.maximized` 仍只有 `background` / `border` 两个颜色字段。

后果：单窗口 Space 的最大化目标与普通平铺 rect 完全一致（最大化不再改变该窗口几何，只进入模式与绘制边框）；不对称 `space_padding` 下四边各自保留配置边距。受限窗居中于该目标区域，边框仍贴合 Space 的 padding ring；`space_padding = 0` 且 `container_padding = 0` 时 ring 为空，边框与窗口边缘重合而被窗口遮住。真机视觉观感登记为 `RM-WINDOW-MAXIMIZE-001`，保持 `待人工验收`。

一致性：GLOSSARY「Maximize」与「Backdrop Surface」同步为单窗口平铺几何与 BelowNormal ring 口径；ADR-0038 同日 Amendment 记录 ring 与 panel frame 的发光外扩。


## Amendment（2026-12-20：恢复常驻平铺焦点边框，退役闪烁焦点环）

Item 208：闪烁的 Overlay 焦点环整体退役（`FocusRingRegistry`、`focusRing` 配置与相关呈现模块全部删除；旧配置残留 `focusRing` 走未知键警告）。焦点视觉重新回到 Underlay：

1. **恢复 `Focused` 状态**：新增 `BackdropState::Focused`，绘制在 BelowNormal(1) Underlay band，只在实时焦点落在当前 Space 的受管平铺窗口时出现；浮窗、非受管窗、全屏、无焦点立即隐藏。
2. **优先级**：`dragTargetActive > dragTarget > dragSource > splitResize > maximized > focused`；最大化或拖放进行中不发射 `Focused`。
3. **视觉 token**：2.0pt `White @ 0.65` 细边、`White @ 0.06` 极淡底托、无发光，与最大化 4pt 强调色粗发光边明显区分。
4. **单例图层与切换动画**：`BackdropSurfaceKey::Focused` 为 Space 级单例；同 Space 内焦点切换复用同一 Underlay `CALayer`，以 200ms ease-out 补间平移到新窗口；首次出现或跨 Space 直接就位。
5. **配置面**：`Focused` 样式不是用户配置项；`focusRing` 段不存在于内置默认文档。
