# 03 — 指针路径：替身命中改用实时 Space 归属，读取失败即不激活

Status: ready-for-agent
Blocked by: 01, 02
Requires: none

Type: task

## 目标

全屏/切 Space 后的 mouse-down 不再因为引擎 adopt 滞后而命中旧 Space 的替身、
把用户弹到那个 Space。替身只有在**实时属于指针所在显示器的 Visible Space** 时
才被当作交互源。这是 [spec §1/§3](../spec.md) 与 owner 决策 3 的实现。

## 背景

`begin_pointer_interaction`（`crates/spool-daemon/src/engine_host/interaction.rs:90-129`）
命中替身后调用 `focus_window_in_current_space` + `activate_window`。命中判据是
`engine.model().tree.find_leaf(window_id)`——即"当前 Space 的树"。进入全屏 Space 后，
引擎要等下一 tick 才 adopt；主循环可能卡 1.5s（`spool status`：max loop 1506ms）。
这段时间里 `current_space` 仍是旧 Space、树非空，于是点击命中的旧 Space 替身被激活，
系统把用户切回旧 Space（真机观测全部是 Space #1）。

owner 已明确：不要做"全屏硬跳过"。真实条件是"引擎状态滞后 + 按旧树命中"，
用实时 Space 归属 + 读取失败即不激活来堵。

## 范围

1. 替换替身命中判据：用 `DesktopReading::spaces_of_window(standin)` 的实时结果，
   要求它包含**指针所在显示器**的 `current_space`。
   - 指针显示器从 `displays()` 的 frame 解析；`begin_pointer_interaction`
     已经为 `current_split_handle_placements()` 读过一次 `displays()`，复用该读取。
   - 指针不在任何显示器内或该屏 `current_space` 为 `None` → 退回
     `DesktopReading::active_space()`。
   - 两者都失败/为空 → fail closed。
2. 不满足时：
   - 不把该替身当作 `DragSource::StandIn`；
   - 不激活、不开始替身拖拽；
   - 继续走真实窗口路径（`window_ids_at` + 当前树）判断。
3. 满足时：行为与今天一致（`focus_window_in_current_space` + 守卫内的激活 + 拖拽）。
4. 不做显式切 Space（决策 3）。

## 验收

- [ ] 替身属于 Space 8、指针显示器 Visible Space 为 7 → mouse-down 不产生激活，
      也不产生替身拖拽；真实窗口路径不受影响。
- [ ] 替身属于 7（可见）→ 产生一次激活，且激活经过 02 的不变式守卫。
- [ ] `fail_spaces_for = Some(standin)` → 不激活、不拖拽。
- [ ] `active_space()` 与显示器 `current_space` 都读不到 → 不激活。
- [ ] 多显示器：替身在显示器 A 的 Space，指针在显示器 B → 不激活。
- [ ] `cargo test -p spool-daemon` 通过。

## 测试

复用 `crates/spool-daemon/src/engine_host/tests.rs` 的
`TestStandIns`（`stand_in: Option<(WindowId, Rect)>`）、`TestDesktop`
（`spaces`、`space`、`displays`、`fail_spaces_for`）与 `TestWriter::activated`。

- 用例 1（核心）：把替身放进当前树并 present，`spaces[standin] = [8]`，
  可见 `space = 7` → `on_pointer_event(MouseDown{point: 命中替身矩形})` 后
  `activated` 为空。
- 用例 2：`spaces[standin] = [7]` → `activated == [standin]`。
- 用例 3：`fail_spaces_for = Some(standin)` → `activated` 为空。
- 用例 4：两块显示器、替身属于 A 屏 Space、指针在 B 屏 → 不激活。
- 反向验证：用例 1 在旧判据（`tree.find_leaf`）下必须变红
  （`activated` 含该替身），证明测试确实钉住了缺陷，而不是恒绿。

## 不在范围

- 不改 `stand_in_at` 的矩形命中实现（它只回答"哪个替身在坐标下"）。
- 不改替身 collection behavior / level / orderFront。
- 不做全屏特判（决策 3）。
- 不改 `check_and_update_focus`（04）。

## Answer

（未实现）
