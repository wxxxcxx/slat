# 06: 把手↔光标同步——慢速拖动时把手落后于鼠标

**需要构建：** 拖动 Split Handle 的全程，把手 pill 每 tick 贴住光标的投影位置——视觉上无可见偏差。窗口替身跟随（票 02）与钳制/三态（票 03）不回归。

Blocked by: none（缺陷票；票 01–03 已在 daemon）

Requires: none（本票验收只含确定性测试；真机验收见 05）

Status: resolved（2026-11-28 实现轮完成；真机项见 05）

Type: task

## 现象

owner 原话：「拖动的时候，随着鼠标移动，把手的位置会和鼠标出现偏差。」daemon 已含票 01–03 代码（nm 验证过），所以这是新路径上把手窗口自身的滞后。

## 验收标准（写死）

- [x] 确定性测试：把手 rect 每 tick 等于光标投影位置，包括逐 tick delta 低于旧阈值（`0.001 × available_length`，1440pt fixture 下 1.44pt）的慢速拖动；tick 合并（引擎 loop 把连续 motion 合并为末点）下仍成立。
  - daemon `split_handle_drag_tracks_the_cursor_through_sub_threshold_and_merged_ticks`：30 个 +1pt tick 每个 pill 中心 == 光标 x；合并批（+40pt 一次）落在同一投影。修复前红：被丢弃的 tick 连把手几何都不发布。
  - domain `sub_threshold_drag_ticks_keep_tracking_the_cursor`：0.5pt/tick（available_length 1000）逐 tick 产出 delta；纯垂直（零 delta）仍 no-op。
- [x] ADR-0014 零 AX 读约束不破坏：改动只在 domain `SplitHandleDrag::drag` 的 delta 判定，拖拽路径仍零 AX 读、零 live read（`interaction.rs` 拖拽 tick 未动）。
- [x] 票 02/03 替身语义不回归：`spool-domain` 324（+1）/ `spool-daemon` 580（+1）全绿，票 02/03 的 5 个跟随/取消/复用/抑制测试原样通过；不新增依赖。

## Answer

### 必答问题

1. **拖拽 tick 里把手窗口何时、经什么路径更新**：每个合并后指针 tick（engine loop 60Hz，`engine_loop.rs:35-61` 把连续 motion 合并为末点、每批恰一个 LoopBoundary），`update_pointer_drag`（`engine_host/interaction.rs:507-536`）在 `adjust_ratio` 后重算 placements 并调 `interaction.update_split_handles_for_space`（interaction.rs:529-532）→ `SystemUnderlay::update_split_handles_for_space`（`spool-platform/src/underlay.rs:559-571`）→ `refresh` → `UnderlayPanel::apply`（underlay.rs:953-986）→ `place_handles` → `place_layer`（`overlay.rs:547-548`，已禁隐式动画）。同步 AppKit/CALayer 直写，无 AX。
2. **滞后来源**：**逐 tick delta 幅度阈值丢弃**。`SplitHandleDrag::drag`（`spool-domain/src/overlay.rs:224-251`）先无条件 `last_point.replace(point)`（:226）再判 `delta.abs() <= 0.001`（旧 :242）丢弃并返回 None；调用方 `update_pointer_drag` 的 `if let Some(change)`（interaction.rs:514）把 adjust_ratio、把手更新、backdrop、替身预览全部挂在 Some 分支上——被丢弃的 tick 连把手呈现都不更新。该阈值是归一化 delta（位移/parent 全长），1440pt 屏上 ≈1.44pt/tick，即低于 ~86pt/s 的拖速把手完全冻结，慢拖时偏差随鼠标移动累积。其余候选逐个排除：
   - **tick 合并/节流**：合并取末点，tick 时位置精确，仅 ≤1 tick 时间滞后（验收允许）。
   - **排在替身预览之后串行**：把手更新（interaction.rs:529）在替身预览（:535）**之前**，且两者同一同步 tick。
   - **AX 写延迟**：把手路径零 AX（见上）。
   - **run loop 被占**：实机只读 RPC `spool status`：60Hz 目标 / 58.4Hz 实际、1360 次 overrun（≈1.3%），无饥饿；≤1 tick 级。
   - **事件时间戳 vs 合成帧错位**：事件入队即达（NSEvent monitor，`system_event_sources.rs:141-188`），CALayer 改动随下一个 runloop/vsync 提交——≤1 帧管线延迟，有界。
   - **几何增益 ≠1**（曾列为高可信假设，**排除**）：delta 归一化用冻结 parent 全长（overlay.rs:172-175），重算边界时 container rects 精确铺排 parent（`tree.rs:299-317` 无 gap 扣除），`d(边界)/d(ratio) = available_length` 严格成立，往返无损。
3. **把手窗口延迟特性与更快写入路径**：把手是 ADR-0028 的常驻 per-Space 面板（`UnderlayPanel`）里的 CALayer sublayer，更新 = 主线程直接 `setFrame`（actions disabled）——这已是不经 AX 的最快路径。与票 02 被否决的「逐 tick 写真实窗口」的区别：那是**别的进程的内容窗口**，写经 AX 三次跨进程属性往返（`system_window_writer.rs:171-190`）且触发闪烁/联动（ADR-0014 §4 否决）；把手是 daemon 自有呈现窗口，AppKit 直写，逐 tick 更新本来就是设计形态（interaction.rs:529 每 tick 调用）。无需新写入路径。
   - 已知有界滞后（不改）：钳制边界处把手停住而光标继续（票 03 语义，有界）；抓取点与 pill 中心的初始偏移 ≤ 半厚度（常量）；≤1 tick + 1 帧合成延迟（物理下限）。

### 修复

- `crates/spool-domain/src/overlay.rs`：`drag()` 的 no-op 判定从 `delta.abs() <= 0.001` 收窄为 `delta == 0.0`（重复事件/纯垂直运动）；任何真实位移逐 tick 应用，光标每 tick 投影到边界。零 AX 读与替身语义不受影响。
- 测试 2 个新增（domain 1、daemon 1），无删改，test-ledger 无需更新。

### 交付

- 提交：7f97cdc1（pre-commit 全套护栏通过，未用 `--no-verify`）。
- `git diff --stat refs/heads/main...HEAD`：见交付汇报。
- rebase `refs/heads/main`：分支基于 main 顶端（89807bbf），rebase 无操作、无冲突。
- 测试计数：domain 323→324（+1）、daemon 579→580（+1），全绿；`cargo fmt --all` 已跑。
- 工具调用计数与降级理由：见交付汇报（transcript 计数）。

## Comments

- 2026-11-28 实现轮创建并解决。w-diagnosing-bugs 全阶段（回路=两个红测试）+ w-implement 收尾；skill 步骤见交付汇报。
