# Unified Layout Pipeline & Fact-Based Animation

## Background & Goal

Spool 目前存在 5 套并行的布局与写窗入口（Settled Pass、Interactive Pass、Maximize/Monocle 独立管线、指针拖拽释放、以及 Appeared/Tab/Toggle 等多处裸写 `WindowWriting::write`），且动画是否触发被硬编码绑在调用方白名单 `PassOrigin::begins_layout_animation()` 上。

这导致了系统性的体验割裂与维护成本：
- 切换浮动（`ToggleFloating`）走 `apply_reflow_layout` → `PassOrigin::Background`，导致平铺窗口重排动画直接消失；
- 窗口进入/恢复/取消隐藏、重新开启平铺（`Toggle`）、规则移动与撤销（`rules undo`）同样落入 `Background` 瞬切，与窗口离开（`WindowGone`）严重不对称；
- `PassOrigin::SplitHandleRelease` 沦为死代码，Split Handle 释放实际绕开布局管线直接写窗；
- Maximize 进/出完全绕开 `LayoutPresentation`、`land()` 和 `finish_layout_pass()`，手写了一套 cover-and-park 与两阶段 sibling deferral 状态机；
- 新窗口出现快速路径（`place_appeared_window`）裸写 `Instant`，导致新窗口瞬切、旧窗口延迟瞬切；
- 不同入口各自遗漏 `mark_overlay_stack_dirty()`、`defer_layout_if_unreadable()`、`echo_ledger` 或 `is_maximizing()` 护栏。

本 Spec 的目标是将全仓所有驱动界面布局的路径收敛到**唯一布局与对账入口**，废除 `PassOrigin` 动画白名单，把动画下沉为基于布局事实的基础默认能力。

## Core Design Principles（已与 Owner 对齐）

### 1. 唯一布局驱动入口

全仓所有布局驱动路径（Settled、Interactive、Maximize 进/出、Split Handle / Slot Drag 释放、新窗口出现、原生 Tab 接管、后台 Space 预排版）收敛为**唯一布局与对账管线**：
- 内部仅按调用场景区分两项正交参数：
  - **事实来源（`FactSource`）**：`Live`（实时读取窗口事实并做完整对账） vs `Cached`（基于 `LayoutMemory` 缓存事实即时重排，不阻塞等待全量 `AXWindows` 快照）。
  - **布局模式（`LayoutMode`）**：`Tiling`（常规平铺树） vs `Maximize`（最大化目标窗 + 周围窗口挤出/缩回）。
- 共享同一套表现层决策（`LayoutPresentation`）、统一落盘（`land()`）、统一收尾（`finish_layout_pass()`、`echo_ledger`、`mark_overlay_stack_dirty()`、`present_current_interaction()`、`defer_layout_if_unreadable()`）。
- 唯一保留在平铺布局管线之外的，仅两类纯单窗非布局原语：
  1. 浮动窗口自身的键盘移动/缩放；
  2. 全屏前单窗 reveal。

### 2. 废除 `PassOrigin` 白名单：2 条移动规则 + 1 个可见性开关

不再由调用方通过 `PassOrigin` 白名单声明「是否允许动画」，而是由统一表现层根据每个窗口的**布局事实**自动决定移动方式：

1. **目标槽位未变（外部漂移纠偏、动画落地微调 `TweenSettleCheck`）**：
   - 不启用替身，直接通过 `WriteIntent::place` 写回目标几何，保留系统 **EUI** 自动过渡效果。
2. **目标槽位/布局变化（所有离散布局迁移，含换位、调比例、切浮动、首次启动接管、开/关平铺、窗口增删/恢复、规则移动/撤销、Maximize 进/出与挤出）**：
   - **可见 Space 且存在屏幕内起点** → 走**替身动画（Stand-in Flight）**；
   - **不可见 Space**（后台 Space 预排/对账）或**物理上无屏幕内起点** → 走同一套布局管线，仅在最底层落盘出口跳过替身飞行，直接写终态。

### 3. 关键场景行为契约

- **窗口进入（新开窗口 / 浮动→平铺 / 最小化恢复 / 取消隐藏）**：
  - 被挤开让位的旧平铺窗口全部走替身动画滑向新槽位；
  - 刚进入的窗口若有屏幕内可见起点（如浮动→平铺、已有初始可见 frame 的新窗口）同步走替身动画滑入目标槽位；物理上无可见起点则直接落位；
  - 删掉 `place_appeared_window` 与原生 Tab 接管的裸写逻辑，新窗口纳入树后直接走统一入口的 `Cached` 模式立刻驱动整个可见 Space 同步动画（不等 1 秒全量快照），快照就绪后再走同一入口的 `Live` 模式校准。
- **替身代理窗解除代理（平铺→浮动、关闭/暂停平铺）**：
  - 普通可见平铺窗切去浮动或关闭平铺时原地不动；
  - 原本因槽位太小被 park 且由替身代理（`SnapshotProxy`）的窗口，解除代理时不再裸写 `unpark`：替身先从当前槽位大小**动画过渡到真实窗口目标大小/位置** → 动画结束后将真实窗口 `unpark` 到替身正下方 → 替身淡出。
- **Maximize / Monocle 进出「挤出屏幕 / 缩回屏幕」**：
  - **进入最大化**：目标窗放大到最大化区域的同时，同 Space 内其他平铺窗口及非 pass-through 普通浮动窗，按其相对最大化目标窗的方位（左/右/上/下/角落）计算屏幕外贴边目标位置，经统一布局入口与目标窗同步走替身动画**挤出屏幕**；动画结束后撤下替身、真实窗口保持 park。sheet/dialog/panel 等 pass-through 窗口留在屏幕上不动。
  - **退出最大化**：目标窗缩回自身平铺槽位（或原浮动位置）的同时，所有被挤出窗口从各自的屏幕外贴边起点生成替身，紧贴目标窗边缘同步滑回各自平铺槽位或原浮动位置；落地后 `unpark` 真实窗口并淡出替身（若槽位仍放不下则保持 `Resident` 替身）。
  - 彻底移除 Maximize 专属的两阶段 sibling deferral（`pending_maximize_exit_siblings`）、独立 stand-in settle（`pending_maximize_standin_settle`）与 `begin_cover_flight` 后门。
- **不可见 Space（后台 Space）**：
  - 与可见 Space 走同一套对账与布局管线，仅通过可见性标志跳过替身动画、直接落盘终态，不创建后台 AppKit 动画、不切 Space、不抢焦点。

## Non-Goals

- 不修改浮动窗口自身的键盘移动/缩放原语。
- 不为不可见 Space 运行 AppKit 替身飞行动画（避免跨 Space 截图/替身归属竞态与中途切屏半空替身）。
- 不新增外部依赖，不放宽 clippy、文件长度（生产 ≤500 行、推荐 ≤300 行）或数字后缀模块基线。
- 不在本 spec 内实现焦点框/最大化边框视觉过渡动画（该需求独立推进）。

## Ticket Breakdown

1. `01-unified-layout-entry-and-fact-based-motion.md` — 建立唯一布局驱动入口与基于事实的「EUI 纠偏 / 替身动画 / 瞬切」决策，废除 `PassOrigin` 动画白名单，立即统一启动接管、重开平铺、规则移动/撤销、窗口增删/恢复与漂移纠偏。
2. `02-toggle-floating-and-proxy-release-animation.md` — 切换浮动（Tiled ↔ Floating）与关闭/暂停平铺接入统一入口，实现替身代理窗解除代理的「替身过渡到真实大小 → unpark 到替身下方 → 替身淡出」完整动画。
3. `03-appeared-and-tab-handover-unified-cached-pass.md` — 移除 `place_appeared_window` 与原生 Tab 接管的裸写逻辑，改由统一入口 `Cached` 模式立刻驱动整个可见 Space 新旧窗口同步动画。
4. `04-pointer-drag-release-through-unified-entry.md` — Split Handle 释放与 Slot Drag 释放/取消收敛至统一布局入口，清理 `PassOrigin::SplitHandleRelease` 死代码。
5. `05-maximize-push-out-and-pull-back-unified-pass.md` — Maximize / Monocle 进出收敛至统一布局入口，实现目标窗与周围窗口（平铺 + 普通浮动）按相对方位同步「挤出屏幕 / 缩回屏幕」动画，移除独立 Maximize 落盘与后门状态机。
6. `06-background-space-unified-pass-and-cleanup.md` — 后台不可见 Space 预排版收敛至统一入口（`SpaceVisibility::Hidden` 瞬切），清理残留 `PassOrigin` / 旧入口与架构文档/ADR 同步，执行全量确定性测试与护栏收尾。
