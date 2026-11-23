# 03 — 指针路径：替身命中改用实时 Space 归属，读取失败即不激活

Status: resolved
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

- [x] 替身属于 Space 8、指针显示器 Visible Space 为 7 → mouse-down 不产生任何激活
      或 Spool 指针交互（普通窗口拖动走 macOS 原生，不经该分支）。
- [x] 替身属于 7（可见）→ 产生一次激活，且激活经过 02 的不变式守卫。
- [x] `fail_spaces_for = Some(standin)` → 不激活、不产生 Spool 指针交互。
- [x] `active_space()` 与显示器 `current_space` 都读不到 → 不激活。
- [x] 多显示器：替身在显示器 A 的 Space，指针在显示器 B → 不激活。
- [x] `cargo test -p spool-daemon` 通过。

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

已实现指针路径的替身 Space 守卫。

改动（`crates/spool-daemon/src/engine_host/interaction.rs`）：

- `begin_pointer_interaction` 在 slot drag / Split Handle 之后读一次 `displays()`，
  这次读取同时供 Split Handle 命中测试（`target_display_in` +
  `split_handle_placements_for`，从 `current_split_handle_placements` 中抽出）
  和替身 Space 判据使用。
- 新增判据 `stand_in_is_in_pointer_space(window_id, point, displays)`：
  - 指针显示器 = `display.frame.contains(point)` 的第一块显示器；
    该屏 `current_space` 即指针 Space。
  - 指针不在任何显示器内、该屏 `current_space` 为 `None`、或 `displays()` 读取失败
    → 退回 `active_space()`。
  - 两者都读不到，或 `spaces_of_window(standin)` 为 `Err`/`None`/空/不含指针 Space
    → **fail closed**：`begin_pointer_interaction` 直接返回，不移动焦点、不激活、
    不弹气泡、不发起任何 Spool 指针交互；只新增一条
    `activation refused across a Space boundary` 诊断（Error，`com.spool` engine）。
  - 满足时顺序不变：`focus_window_in_current_space` →
    `activate_in_visible_space(window_id, ActivationSpaceOrigin::Pointer)`（02 的守卫，
    现在首次被指针路径使用，`#[allow(dead_code)]` 已删除）→ `present_focus_backdrop`。
- 不显式切 Space（决策 3）；未改 `stand_in_at`、替身 collection behavior / level /
  orderFront、全屏特判与 `check_and_update_focus`。

测试（`crates/spool-daemon/src/engine_host/tests.rs`）：

- 新增 `host_with_stand_in_click_target`（stand-in + drag 树 + 清空激活日志，可选
  显示器清单在 `start()` 前安装）、`click_pointer_at` 与
  `assert_click_was_not_a_spool_interaction`（无激活、无气泡、焦点不动、
  无 slot drag、无 Split Handle drag）。
- 七个用例覆盖票面五个场景与两条回退规则：
  1. `clicking_a_stand_in_outside_the_visible_space_does_not_activate`（核心）
  2. `clicking_a_stand_in_in_the_visible_space_activates_it_once`
  3. `clicking_a_stand_in_with_unreadable_space_membership_does_not_activate`
  4. `clicking_a_stand_in_while_no_space_is_readable_does_not_activate`
     （`TestWorld` 新增 `fail_active_space` 开关，`TestDesktop::active_space` 可返回 Err）
  5. `clicking_a_stand_in_on_another_display_does_not_activate`
     + 对照 `clicking_a_stand_in_in_the_pointer_display_space_activates_it`
     （同一多屏布局、替身改属指针屏 Space 则激活）
  6. `clicking_a_stand_in_off_every_display_falls_back_to_the_active_space`
  7. `clicking_a_stand_in_on_a_display_without_a_current_space_uses_the_active_space`
- 既有 `clicking_a_stand_in_focuses_and_activates_the_real_window` 保持通过。

反向验证：

- 实现前（未加守卫、仍直接 `activate_window`）运行核心用例 1，结果为 **FAILED**：
  `assert!(world.borrow().activated.is_empty())` 失败，即 `activated` 含该替身 —
  测试确实钉住了缺陷。
- 实现后又临时移除守卫复跑：用例 1 仍失败（这次在 `backdrop` 断言处），
  说明用例对“不变式在指针路径被绕过”敏感；而 `activated` 在该次实验中由 02 守卫
  拦下，因此**真正区分“指针显示器判据”的是多显示器用例 5/对照**，用例 1 钉的是
  “替身命中无守卫”这一 main 缺陷本身。

命令与结果：

- `cargo test -p spool-daemon` → 263 passed, 0 failed。
- `cargo check -p spool`（spool-daemon 的唯一下游）→ Finished，无 warning。
- `cargo fmt --all -- --check` → 通过。
- 按 owner 指示未运行 `cargo test --workspace`、`swift test --package-path .`、
  `./scripts/check` 与 pre-commit hook；提交使用 `git commit --no-verify`。
- 真机行为（用户不再被弹走）仍由 `05-real-machine-verification.md` 的
  `待人工验收` 承担，本票未写成通过。

已知限制：

- 每次命中替身的 mouse-down 现在有两次 `spaces_of_window`：本票的指针判据一次，
  02 守卫再一次；`displays()` 也读两次（指针判据一次，02 守卫的 `visible_spaces()`
  一次）。spec §3 的「只新增一次 `spaces_of_window`」只对 03 自身成立；
  要合并第二次需给 02 的守卫传入已解析的指针 Space，属 02 的接口变更，未在本票做。
- 按 owner 的测试范围只跑了 `cargo test -p spool-daemon` 与下游 `cargo check`；
  未跑全量与护栏脚本，护栏结果待合并前由 owner/CI 补齐。
