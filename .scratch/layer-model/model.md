# 屏幕对象模型

这份短文只回答一个问题：**屏幕上有哪几类东西、各自是什么、放在哪。** 它是后续分层工作的共同基准，不写实现方案、不写票、不写测试与迁移步骤。

一切以「普通窗口」为参照。普通窗口（真实应用窗口）不属于 Spool 的三类对象，但 Spool 的所有画板与替身都相对它定位。

层级映射见 `crates/spool-platform/src/presentation.rs:63-69`：`Normal = NSNormalWindowLevel`，`Floating = NSFloatingWindowLevel`，`BelowNormal(n) = NSNormalWindowLevel - n`。枚举定义在 `crates/spool-domain/src/presentation.rs:48-51`。

---

## 1. Underlay 画板

**是什么**：每 Space 一块透明面板，位于普通窗口**下方**（`BelowNormal(1)`），不接收鼠标事件，只做绘制。

**成员**：backdrop band、分割把手（Split Handle）、slot 拖拽把手（Slot Drag Handle）、maximized 边框。

**放在哪**：普通窗口之下。它允许被普通窗口和浮动窗口遮挡——owner 明确接受这一点。因此它的成员在窗口覆盖处不可见是可接受结果，而不是缺陷。

**现在 vs 目标**：

- 现在：**N 个独立 NSWindow**。每个 `(SpaceId, BackdropSurfaceKey)` 一个 `BackdropWindow`，键与集合见 `crates/spool-platform/src/backdrop.rs:29-40`，模块注释写明 “One borderless window per `(Space, surface key)`”（`backdrop.rs:3-5`）。band 的层级由 `BackdropStateStyle` 决定，默认 `BelowNormal(1)`（`crates/spool-domain/src/presentation.rs:357-359`）。
- 现在：上面四个成员并**不全**在这 N 个窗口里。分割把手与 slot 拖拽把手是 Floating overlay 里的 layer（`crates/spool-platform/src/overlay.rs:458-552`）；maximized 边框也被标成 `Floating` 并由 overlay 绘制（`crates/spool-domain/src/presentation.rs:416-423`、`overlay.rs:554-612`）。
- 目标：**一块 per-Space 面板**。四个成员都成为这块面板里的 CALayer。现在是「N 个 band 窗口 + 1 个 Floating overlay 窗口」承载这些内容，目标是「1 块 Underlay 面板」。本文只说这个目标，不展开怎么做。

> 模型层面的后果：`GLOSSARY.md:256-262` 现在把 Backdrop Surface 定义成「平台侧映射成一个 AppKit 窗口」；分层后它应是 Underlay 面板里的一个 layer。术语表那句实现描述需要同步，但不在本文改。

---

## 2. Overlay 画板

**是什么**：每 Space 一块全屏透明面板，当前实现为 `OverlayWindow`，一个 borderless 非激活 `NSPanel`，层级 `Floating`（`overlay.rs:364-377`、`overlay.rs:379-392`、`overlay.rs:805-823`）。

**里面只有 CALayer，没有子窗口**：`OverlayWindow` 的字段是一个 `NSPanel`、一个 content view、一个 root `CALayer` 和若干子 layer 注册表（`overlay.rs:364-377`）；模块注释也写明每个交互把手都是其中的 `CALayer`（`overlay.rs:1-8`）。

**现在装什么**：分割把手、slot 拖拽把手、拖动轮廓、maximized 边框（`overlay.rs:458-612`）。

**目标装什么**：只装瞬态反馈——拖拽轮廓/目标、split resize 高亮。**把手（分割把手与 slot 拖拽把手）从 Overlay 移到 Underlay；maximized 边框也归 Underlay。** 于是 Overlay 在静止时没有任何成员。

> 模型层面的后果：`GLOSSARY.md:329-334` 的 Interaction Overlay 目前明确承载 Split Handle、Slot Drag Handle、拖动轮廓与最大化边框；分层后这四者的归属被拆到两块画板，术语需要重写。`GLOSSARY.md:270-272` 与 `:326-327` 说把手是 overlay 里的 layer，同样要改。

---

## 3. Proxy 窗口

**是什么**：每个受管理窗口对应一个 Spool 自有的真实 `NSWindow`，懒创建后**常驻**。它就是现有替身（Stand-In）窗口：`StandInWindow` 定义在 `crates/spool-platform/src/system_standin.rs:92`，由 `SystemStandInPresenter` 持有（`system_standin.rs:231-240`）；`StandIn` 只是 `WindowId` 的别名（`crates/spool-domain/src/standin.rs:5`）。

**现在 vs 目标**：
- 现在：窗口在 `proxy()` 里懒创建（`system_standin.rs:406`），`dismiss()` 里 `windows.remove` 并 `orderOut`（`system_standin.rs:571-579`），即「创建—销毁」。
- 目标：窗口懒创建后常驻，只切换状态与属性，不再因 dismiss 而销毁。

**只有两个状态**（owner 已拍板，取代早先的 Hidden / StandIn / Animation 三状态）：

| 状态 | 含义 |
|---|---|
| `Hidden` | 窗口存在但不在场上；`orderOut`，截图与控件都不显示。 |
| `Shown` | 窗口在场上，显示替身截图（可叠加控件）。即现在的 StandIn 呈现形态。 |

**`Shown` 的属性（不是状态）**：

- **是否显示控件**：traffic lights / blur band（Stand-In Controls）。现有落点是 `StandInControlsPresentationSpec.enabled`（`crates/spool-domain/src/presentation.rs:109-111`）与 `set_controls_visible`（`system_standin.rs:582-590`）。
- **位置与尺寸**：可以是动画中的**中间 frame**，不必是终点 frame。
- **层级**：`Normal`（当前 `StandInPresentationSpec` 默认，`crates/spool-domain/src/presentation.rs:74-80`）或按下面的 open question 决定。
- **内容**：截图（`StandInContent::Snapshot`，`standin.rs:11-14`）；无截图时是毛玻璃底板加徽标。

**“动画中”不是第三个状态**，而是 `Shown` 的一种属性组合：**控件关闭 + frame 跟随中间帧**。

**状态转换（文字版）**：

```
                引擎需要替身占位 / 动画开始
      Hidden ───────────────────────────────▶ Shown
         ▲                                      │
         │  目标位置能显示真实窗口                │  Shown 内部只更新属性：
         │  （见下「结束状态由事实决定」）          │  frame / 控件显隐 / 层级
         └──────────────────────────────────────┤
                                                │
      Hidden ──── 窗口关闭、pause、Space 退休 ────┘

  即：Hidden ──▶ Shown（开始呈现）
      Shown  ──▶ Shown（原地换属性，含动画中间帧）
      Shown  ──▶ Hidden（结束且真实窗口可显示，或对象消失）
```

**结束状态由事实决定**：动画结束（或任何一次替身呈现结束）后，**不是无条件回 `Hidden`**。看目标位置能否显示真实窗口：能 → `Hidden`；不能 → 保持 `Shown`，由替身占位。

判定“能显示”需要的事实：

1. **目标 Space 是否可见**：`spaces_of_window` 的 live 读数与 Visible Space 集合相交（`crates/spool-domain/src/ports.rs:434`；术语见 `GLOSSARY.md:362-363`）。
2. **frame 是否在屏内**：目标矩形是否落在 owner display 的 `visible_frame` 内（`crates/spool-domain/src/display.rs:12-16`；现有同判据见 `layout.rs:77-80` 调用的 `frame_is_visible`）。屏外（含离屏停放）一律不算。
3. **窗口是否最小化 / 隐藏**：`is_minimized`、`is_hidden`（`crates/spool-domain/src/ports.rs:81-91`；动作确认用的 `WindowControlState` 见 `:29-33`）。
4. **写入是否落地**：写入本身是「发出即返回、不读回」，所以要看结果与回读：`WindowWriteError`（`ports.rs:118-123`）、被应用夹住/量化的 `ApplicationClamped`（`layout.rs:99-102`）、以及下一次读到的 live frame 是否等于目标（`GLOSSARY.md:526-528` 的 Window Writer 与 Unconfirmed Retry）。窗口不存在记 `WindowNotFound`。

任何一项说“不能”，就留在 `Shown`；全部说“能”，才 `Hidden`。读不到事实不等于能显示：按仓库规则应视为不能（保守留在 `Shown`），不静默当作成功。

---

## 三条不变式

1. **没有手势、没有动画时，普通窗口之上零窗口；Overlay 画板零可见图层。** 常驻画板若存在，也必须没有任何可见 layer，使其在视觉与命中上都等同不存在。
2. **画板里只有 CALayer，没有子窗口。** Underlay 与 Overlay 都是「一块面板 + 若干 layer」，不得用子 NSWindow 承载成员。
3. **Underlay 允许被普通窗口与浮动窗口遮挡。** 这是 owner 明确接受的取舍，不是待修的问题。

---

## 必须回答：`Animation` 是否值得现在就定义？

**Owner 已把第三状态坍缩**，所以问题变成：`Shown` 的「中间帧 + 控件关闭」这组属性，现在是否值得写成模型的一部分？

**我的判断（供协调者/owner 定，不替他们决定）**：在**模型**里写成 `Shown` 的属性组合，值得；在**代码**里实现动画，现在不值得。

理由：这组属性本身没有新的状态机，只是 `Shown` 已有的 frame 与控件两个属性的取值，写进模型不会增加复杂度。但它是否会被用到，完全取决于 #109 是否选路线 A（Spool 自己用替身做 overlay 动画，真实窗口瞬时到位；见 `.scratch/window-move-animation/wm-research.md:160-210`）。若 #109 选路线 B（Spool 逐帧写真实窗口的 AX，真实窗口自己动），替身从不参与移动，这组属性就永远用不到——那时它就是**未使用的复杂度**，不该进入实现。因此：模型里保留为能力描述，实现前等 #109 的路线决定。这属于「接口预留」还是「未使用复杂度」，取决于那个决定，而不是现在能单独回答的。

**层级仍是 open question（不由本模型定）**：`Shown` 在动画中应处于哪一层？

- **(a) 与真实窗口同层（`Normal`，按窗口栈参与遮挡）**：更忠实于 macOS 的真实行为——真实窗口移动时**不会**浮到最上层，它保留原窗口栈位置，可能被其它窗口遮住。替身若同层，也会被遮住，动画不会假装“置顶”。代价是：替身可能在滑动途中被别的窗口盖住，而且它与自己正在代表的真实窗口同层，两者相交时的前后关系需要额外定义。
- **(b) 高于普通窗口（`Floating`，当前草稿的假设）**：动画永远可见、不会被别的窗口吃掉。代价是它违背真实窗口的层级语义：一个只是“移动中”的窗口不该盖住其它应用窗口，视觉上会变成“移动即置顶”。

判断依据就是这一条：**真实窗口移动时并不浮到最上层**。所以 (a) 更符合事实；但 (a) 有替身与自身真实窗口同层的前后关系问题，(b) 简单但语义失真。**这是 open question，请协调者/owner 定，本文不选。**

---

## 与现有术语的冲突（记录，不在本文修）

- `GLOSSARY.md:256-262` **Backdrop Surface**：现在写成“映射成一个 AppKit 窗口”；目标是一块 Underlay 面板里的 layer。
- `GLOSSARY.md:329-334` **Interaction Overlay**：现在承载把手与最大化边框；目标只剩瞬态反馈。
- `GLOSSARY.md:270-272` **Split Handle** 与 `:326-327` **Slot Drag Handle**：现在写成 overlay 里的 layer；目标在 Underlay。
- `GLOSSARY.md:336-340` **Input Shape**：现在定义在 Interaction Overlay 上，并包含全部把手矩形；把手移入普通窗口下方的 Underlay 后，命中区域由谁承载变成模型未决问题（见下）。

## 开放问题（本文不决定）

1. **动画中 `Shown` 的层级**：`Normal` 还是 `Floating`（见上）。
2. **maximized 边框进 Underlay 后是否还能被看见**：`GLOSSARY.md:260-262` 记录“最大化窗口铺满 `visibleFrame`，band 会被完全遮住”，所以该边框今天被特意画在窗口之上。若按本模型移入普通窗口下方的 Underlay，它会不可见。需确认这是 owner 接受的结果，还是 maximized 边框应留在 Overlay。
3. **Underlay 位于普通窗口下方后，把手如何接收输入**：把手当前是 Floating overlay 的 `Input Shape` 成员（`GLOSSARY.md:336-340`、`overlay.rs:1-8`）；Underlay 在普通窗口下方时，只有未被窗口覆盖的像素能到达它。这是模型与现行输入的冲突，需在后续步骤回答。
4. **`Shown` 动画属性是否进入实现**：等 #109 路线决定（见上）。
