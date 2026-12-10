# Toast：Interaction Overlay 上的瞬态提示

> **历史文档（superseded，2026-12-10）：** Toast 已升格为每块显示器一个的常驻跨 Space 瞬态窗口，不再挂在 Interaction Overlay 上；当前规格是 [`.scratch/toast-window/spec.md`](../toast-window/spec.md) 与 ADR-0038 的 2026-12-10 Amendment。本文只保留旧方案与历史验收事实。

> **Status:** ready-for-agent
> **来源：** Item #153（owner 2026-12-06 拍板：叫 Toast，场景 1–6 全上）
> **前置阅读：** ADR-0038 及其 2026-12-06 Amendment（Overlay 瞬态过渡层、`active_focus_ring_count`、静止态定义）、ADR-0043 / ADR-0045（Overlay 常驻判据与 `input_shape`）、`GLOSSARY.md`（Interaction Overlay / Input Shape / Focus Ring / Overlay Reveal）

## 问题陈述

Spool 有若干「用户刚做了一个操作、状态确实变了、但屏幕上没有任何提示」的瞬间：切换 Space 后不知道落到了第几个；Monocle、平铺开关、暂停只有布局后果；比例预设循环时看不出当前值；窗口切到浮动层后只在下一次拖动时才发现；多显示器下聚焦/移动容器后不知道到了哪块屏。其他窗口管理器的通行解法是 OSD/HUD，安卓叫 Toast。

## 解决方案

在 **Interaction Overlay**（每 Space 一块的 Floating 面板）上新增 **Toast**：一段短促的大字文本，出现后自动淡出，只描述「你刚做了什么 / 状态变成了什么」，永不承载可交互内容、永不进入 `input_shape`。

场景（owner 全选）：

1. **Space 切换**：`3 / 4`——当前 Space 在 Known Spaces 顺序中的序号 / 总数；总数为 1 时不显示。
2. **Monocle 开关**：`MONOCLE ON` / `MONOCLE OFF`。
3. **平铺开关与暂停**：`TILING ON` / `TILING OFF` / `TILING PAUSED — <原因>`（Stage Manager 暂停带原因一行）。
4. **比例预设循环**：当前 share（`0.5` → `0.618`）。
5. **窗口层级切换**（`toggleWindowLayer`）：`FLOATING` / `TILING`。
6. **显示器聚焦 / 移动容器到显示器**：目标显示器名；**只在多显示器时显示**。

不提示的对象：焦点切换（已由 Focus Ring 覆盖）、拖拽与调比（有直接视觉后果）、rescue / reconcile（价值最低，本次不做）。

## 用户故事

1. 作为一个用户，我想在切换 Space 后看到「3 / 4」并自动消失，以便确认落到了哪个 Space。
2. 作为一个用户，我想在单显示器只有一个 Space 时不被打扰，以便不出现「1 / 1」。
3. 作为一个用户，我想在开关 Monocle、平铺、暂停时看到一行大字，以便知道模式确实切换了。
4. 作为一个用户，我想在 Stage Manager 导致暂停时看到原因，以便知道去哪里解决。
5. 作为一个用户，我想在循环比例预设时看到当前数值，以便停在想要的 share。
6. 作为一个用户，我想在窗口切层后看到 `FLOATING` / `TILING`，以便知道之后的拖动语义。
7. 作为一个用户，我想在多显示器下聚焦/移动后看到显示器名，以便确认落到了哪块屏。
8. 作为一个用户，我想让连续操作快速替换上一条提示而不是排队，以便提示始终是最新的。
9. 作为一个用户，我想让提示不拦截任何点击，以便它只是视觉反馈。
10. 作为一个用户，我想让提示位置与字号在不同分辨率下观感一致，以便 1080p 与 4K 都不突兀。
11. 作为一个用户，我想能一键关掉 Toast 并调整停留时长与位置，以便按习惯调。
12. 作为一个维护者，我想让 Toast 与 Focus Ring 共用「瞬态过渡层」的事实口径，以便 Overlay 的静止态不变式不被破坏。
13. 作为一个维护者，我想让六种场景都通过同一「发一条 Toast」入口，以便不出现六套计时状态。

## 实现决策

- **载体**：所属 Space 的 Interaction Overlay 面板上一个独立 `CALayer`（文本用 `CATextLayer`），出现 → 停留 → 淡出 → 自删；永不进入 `input_shape`；不是新的事件源（ADR-0014）；Space 显隐随面板。
- **节拍**：进入 0ms、停留 `durationMs`（默认 800）、淡出 300ms（与 `focusRing.durationMs` 同族的常量，归 `spool-domain::presentation` 的 `ToastPresentationSpec`）。同一 Space 同一时刻只有一条：新 Toast 直接替换在途 Toast（latest wins，不排队）。
- **位置与尺寸**：默认在 owner display 的 `visibleFrame` 上方居中（离顶边留固定 inset），字号随 `visibleFrame` 高度成比例（常量在 domain）；多显示器时 Toast 落在**事件目标所在显示器**的 Space 面板上（显示器切换 = 目标屏；Space 切换 = 新 Space 的 owner display）。
- **文本契约**：文本由 daemon 侧的纯函数产出（`ToastText`：一行主文本，可选一行副文本），平台只做映射；所有字面常量（`MONOCLE ON` 等）集中在 domain。
- **触发点**：六类事件各自在**状态已实际改变之后**发 Toast（Space 切换落地后、Monocle 开关成功后、tiling 状态与暂停原因变化时、比例循环生效后、层级切换后、显示器聚焦/移动成功后）；失败或被拒绝的操作不发。
- **事实口径**：`OverlayPanelFacts` 新增 `active_toast_count`；`visible_layer_count` 不计入在途 Toast；静止态定义（ADR-0038 Amendment）扩展为「无手势、所有环淡出、Toast 已消失」。ADR-0038 再追加一条 Amendment。
- **配置**：`toast = { enabled, durationMs, position }`，默认 `true` / `800` / `"top"`；`position` 只接受 `top`（本次唯一值，为将来 `center`/`bottom` 留位）。`enabled = false` 时六类触发点都不产出 Toast，但状态变化本身照常发生。
- **展示协调**：Toast 与 Focus Ring 互不依赖、可同时在途；Toast 不参与 Overlay Reveal 的显现裁决（它没有热区，不需要遮挡计算）。

## 测试决策

- **domain 纯函数**：六类 `ToastText` 的文案与条件（Space 总数为 1 不发；显示器场景单显示器不发；暂停原因拼接）；`latest wins` 的替换判定；位置与字号按 `visible_frame` 的计算。
- **platform**：`panel_facts` 在 0/1 条在途 Toast 时 `visible_layer_count == 0` 且 `active_toast_count` 正确；新文件通过唯一几何漏斗与文件长度/白名单守卫（`overlay/window.rs` 已近 500 行，Toast 必须独立文件）。
- **daemon**：六类触发点各一条「状态改变后发、失败不发」的 host 测试；`enabled=false` 零 Toast；Space 切换落地后才发。
- **真机项**（`待人工验收`）：六类 Toast 的观感与位置、快速连切的替换、多显示器落在目标屏、Toast 不拦截点击、静止态零可见图层。

## 不在范围内

- 焦点切换提示（Focus Ring 已覆盖）、拖拽/调比提示、rescue/reconcile 提示。
- 除 `top` 以外的位置、自定义字体/颜色、多行富文本。
- 持久化或历史记录；与 macOS 通知中心的任何集成。
- App（菜单栏 Swift 端）的任何改动。

## 票拆分

- `issues/01-toast-core-and-space-switch.md` — Toast 载体、spec、facts 字段、配置段 + Space 切换 `3 / 4`。无阻塞（可与 Item #152 文档票并行；实现排在 #150 票 03 之后以免同文件冲突）。
- `issues/02-toast-five-more-scenes.md` — Monocle、平铺/暂停、比例预设、层级切换、显示器五类文案与触发点 + ADR-0038 Amendment 与 GLOSSARY。阻塞于 01；其中 Monocle 文案阻塞于 #150 票 05。
