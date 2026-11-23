# 03 — 指针路径：替身命中改用实时 Space 归属，读取失败即不激活

Status: ready-for-agent
Blocked by: 01, 02
Requires: none

Type: task

## 目标

mouse-down 不再因为替身命中缺少 Space 守卫而激活其它 Space 的替身、把用户弹到那个
Space。替身只有在**实时属于指针所在显示器的 Visible Space** 时才被当作交互源。
这是 [spec §1/§3](../spec.md) 与 owner 决策 3 的实现。

## 背景

`begin_pointer_interaction`（`crates/spool-daemon/src/engine_host/interaction.rs:110-146`）
在 `standins.stand_in_at(point)` 命中替身后**没有任何 Space 校验**，直接调用
`focus_window_in_current_space` + `activate_window`（`:141-145`）。而 `stand_in_at`
按所有 Space 的 `presented_rects` 命中（`standin_host.rs:285-288`），所以**任意坐标
落在任意 Space 的替身矩形上都会无条件激活**。受管窗口都在 Space #1，于是激活把用户
拉回 #1（真机观测全部是 Space #1）。

旧版本曾用 `engine.model().tree.find_leaf` 过滤替身命中，该守卫在 main 上已被删除。
因此这不是"引擎 adopt 滞后"才有的竞态：**即使引擎状态完全新鲜，只要没有 Space 守卫，
点击落在其它 Space 的替身矩形上照样激活**。全屏只是最容易撞上旧替身矩形的场景之一，
不是唯一场景。

owner 已明确：不要做"全屏硬跳过"。用实时 Space 归属 + 读取失败即不激活来补上缺失的守卫。

## 范围

1. 替换替身命中判据：用 `DesktopReading::spaces_of_window(standin)` 的实时结果，
   要求它包含**指针所在显示器**的 `current_space`。
   - 指针显示器从 `displays()` 的 frame 解析；`begin_pointer_interaction`
     已经为 `current_split_handle_placements()` 读过一次 `displays()`，复用该读取。
   - 指针不在任何显示器内或该屏 `current_space` 为 `None` → 退回
     `DesktopReading::active_space()`。
   - 两者都失败/为空 → fail closed。
2. 不满足时：不把该替身当作交互源——不激活、不发起任何 Spool 指针交互。
   该 handler 只负责 slot drag、split handle 与替身点击；普通窗口拖动由 macOS 原生
   处理，不存在真实窗口回退分支。
3. 满足时：行为与今天一致（`focus_window_in_current_space` + 守卫内的激活）。
4. 不做显式切 Space（决策 3）。

## 验收

- [ ] 替身属于 Space 8、指针显示器 Visible Space 为 7 → mouse-down 不产生任何激活
      或 Spool 指针交互（普通窗口拖动走 macOS 原生，不经该分支）。
- [ ] 替身属于 7（可见）→ 产生一次激活，且激活经过 02 的不变式守卫。
- [ ] `fail_spaces_for = Some(standin)` → 不激活、不产生 Spool 指针交互。
- [ ] `active_space()` 与显示器 `current_space` 都读不到 → 不激活。
- [ ] 多显示器：替身在显示器 A 的 Space，指针在显示器 B → 不激活。
- [ ] `cargo test -p spool-daemon` 通过。

## 测试

复用 `crates/spool-daemon/src/engine_host/tests.rs` 的
`TestStandIns`（`stand_in: Option<(WindowId, Rect)>`）、`TestDesktop`
（`spaces`、`space`、`displays`、`fail_spaces_for`）与 `TestWriter::activated`。

- 用例 1（核心）：present 一个替身（命中按 `presented_rects`，不依赖当前树），
  `spaces[standin] = [8]`，
  可见 `space = 7` → `on_pointer_event(MouseDown{point: 命中替身矩形})` 后
  `activated` 为空。
- 用例 2：`spaces[standin] = [7]` → `activated == [standin]`。
- 用例 3：`fail_spaces_for = Some(standin)` → `activated` 为空。
- 用例 4：两块显示器、替身属于 A 屏 Space、指针在 B 屏 → 不激活。
- 反向验证：用例 1 在 main 的现状（替身命中无 Space 守卫）下必须变红
  （`activated` 含该替身），证明测试确实钉住了缺陷，而不是恒绿。

## 不在范围

- 不改 `stand_in_at` 的矩形命中实现（它只回答"哪个替身在坐标下"）。
- 不改替身 collection behavior / level / orderFront。
- 不做全屏特判（决策 3）。
- 不改 `check_and_update_focus`（04）。

## Answer

（未实现）
