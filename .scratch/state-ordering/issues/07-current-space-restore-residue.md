# 07: 多屏对账结束后不得把 current Space 留在遍历残值上

Status: ready-for-agent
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

- [ ] 双 Visible Space，活动显示器不报告 current Space：趟结束后 `current_space` 是进入时的那个
      （当它可见时），不是 BTreeMap 最后一个。
- [ ] 活动显示器可读：仍切到它报告的 Space（现有行为）。
- [ ] 进入时的 Space 已不可见：走 `read_active_space()`；再失败则保持不动并报一条诊断。
- [ ] 单显示器路径不回归。
- [ ] `cargo test -p spool-daemon` 通过。

## 测试范围

- `crates/spool-daemon/src/engine_host/tests.rs`：fake desktop 需要能表达"两个 visible Space、
  活动显示器 current_space = None"。现有 `single_display_with_spaces` / `live_window` fixture
  可扩展；断言 `engine.current_space()` 与 `present_backdrop` 的 Space。
- 需要一条"恢复失败 + 进入时 Space 不可见"的诊断断言。

## 真机项（待人工验收）

- [ ] `RM-FOCUS-002`（Focus Display 跨屏命令）— 待人工验收
- [ ] `RM-DISPLAY-001`（多屏恢复归属）— 待人工验收
