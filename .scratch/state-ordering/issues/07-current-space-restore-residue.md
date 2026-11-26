# 07: 多屏对账结束后不得把 current Space 留在遍历残值上

Status: resolved
Blocked by: none
Requires: none

**用户可见结果：** 多显示器上，一次对账（或一次显示器读数抖动）之后，焦点气泡、handle 与不切换
Space 的命令仍指向用户正在看的 Space，而不是遍历顺序里最后一个被访问的 Space。

**依据：** ADR-0032 约束 1 的边界（后台 pass 不得留下没有事实依据的派生状态）；审计 V9。对账按
`BTreeMap` 顺序遍历 Visible Spaces（`crates/spool-daemon/src/engine_host.rs:2544`），结束时用
`if let Ok(displays) = …` 恢复活动 Space（`:2566`）；条件不成立时 `engine.current_space()` 停在
最后遍历到的 Space。

## 要做的

1. 遍历前记录进入时的 `engine.current_space()`，作为恢复失败时的回退值。
2. 恢复顺序：活动显示器报告的 current Space → 进入时的 current Space（如果它仍在 Visible Space
   集合里）→ `read_active_space()`（已有、带诊断）→ 保持不动。
3. 恢复失败要报诊断（可复用 `report_error("visible display Spaces unreadable", …)`），不要静默。
4. 不要改变单显示器路径的行为，也不要把 `visible_spaces()` 的失败变成新的重试标记。

## 验收

- [x] 双 Visible Space，活动显示器不报告 current Space：趟结束后 `current_space` 是进入时的那个
      （当它可见时），不是 BTreeMap 最后一个。
- [x] 活动显示器可读：仍切到它报告的 Space（现有行为）。
- [x] 进入时的 Space 已不可见：走 `read_active_space()`；再失败则保持不动并报一条诊断。
- [x] 单显示器路径不回归。
- [x] `cargo test -p spool-daemon` 通过。

## 测试范围

- `crates/spool-daemon/src/engine_host/tests.rs`：fake desktop 需要能表达"两个 visible Space、
  活动显示器 current_space = None"。现有 `single_display_with_spaces` / `live_window` fixture
  可扩展；断言 `engine.current_space()` 与 `present_backdrop` 的 Space。
- 需要一条"恢复失败 + 进入时 Space 不可见"的诊断断言。

## 真机项（待人工验收）

- [ ] `RM-FOCUS-002`（Focus Display 跨屏命令）— 待人工验收
- [ ] `RM-DISPLAY-001`（多屏恢复归属）— 待人工验收

## Answer

多屏对账的恢复步骤从"一次 `if let Ok(displays)`"改成显式回退链，遍历残值不再可能成为
`current_space`：

- `sync_visible_spaces_with_snapshot` 在遍历前记录 `space_at_pass_start =
  engine.current_space()`。
- 新 helper `restore_current_space_after_traversal` 按 活动显示器报告的 current Space →
  `space_at_pass_start`（仅当它仍在本次 Visible Space 集合里）→ `read_active_space()` →
  保持不动 的顺序恢复。
- 恢复失败不再额外报第二条诊断：`read_active_space()` 已经带诊断（`active Space unreadable`），
  重复上报会让一次失败产生两条 Error。失败时模型停在遍历结束的位置，交给下一次动作。
- `visible_spaces()` 的失败仍按原路径早退，不新增重试标记；单显示器路径进入的逻辑不变。

测试（`crates/spool-daemon/src/engine_host/tests.rs`）：

- 新增 `multi_display_sync_restores_the_space_the_pass_started_on_when_the_active_display_reports_none`：
  两个 Visible Space、活动显示器 `current_space = None`；把 `active_space()` 的返回值设为 8，
  证明 7 只可能来自"进入时的 Space"回退（不是残值 8，也不是 reader）。同时断言
  `backdrop_spaces` 最后一次呈现使用 7。
- 新增 `multi_display_sync_prefers_the_active_display_space_over_the_starting_space`：进入时为 8、
  活动显示器报告 7，结束后是 7（现有行为不回归）。
- 新增 `multi_display_sync_falls_back_to_the_active_space_reader_when_the_starting_space_is_gone`：
  进入时的 7 已不可见，`active_space()` 返回 10，结束后是 10（既非进入值也非残值）。
- 新增 `multi_display_sync_diagnoses_a_restore_with_no_readable_space`：reader 失败时保持残值 8，
  且 `active Space unreadable` 恰好出现一次（锁住"一条诊断"）。
- 夹具新增 `displays_with_an_active_display_reporting_no_current_space` 与
  `displays_where_only_one_space_is_visible_and_the_active_display_reports_none`，后者复用
  `side_by_side_displays`。

结果：`cargo test -p spool-daemon` 377 passed。
