# 04: 窗口规则 —— Space 与 Slot 动作、读回提交与有界重试

Status: ready-for-agent
Blocked by: 03（窗口规则 v1 —— 匹配、浮动/忽略与首条命中）
Requires: macos-27, accessibility, gui-session, active_multi_space, window_space_write

**解除条件：** spec 的 Q3（Space 目标与 index 基准）、Q4（Slot 序数）、Q7（startup 收编）、Q8（follow）、Q9（失败重试）、Q16（不可写窗口）拍板后转 `ready-for-agent`。

**用户可见结果：** 一条规则可以让新窗口自动落到指定 Space 的指定槽位，或按「该显示器第 N 个 Space」落位；动作失败时窗口留在原地并留下可读诊断，不会消失、不会被 park。

**依据：** spec 的「动作」「时机与 Decision 生命周期」「失败、重试与降级」「与现有机制的交互」；ADR-0013、ADR-0016、ADR-0017、ADR-0032、ADR-0033。

**共享前置（不重复造票）：** 「窗口属于哪块屏」与「新窗口落在哪个 Space」由多屏 spec §1.3 / Q1 / Q6 与多屏票 01、02、05 定义；本票只消费 Owner Display 与窗口 live Space 归属，不新增 `window → display` 推导，也不重复定义跨屏落点。多屏 spec §2.4 的「显式规则」层就是本票的动作。

## 要做的

1. `action.space`：接受 `{ id }` 或 `{ index }`（1-based，互斥）。`index` **复用多屏的 Owner Display 推导**（多屏 spec §1.3 / Q1 / 多屏票 01）与窗口 live Space 归属（多屏票 02）；跨屏移动的目标/插入/读回语义复用多屏 Q6 / 票 05。按窗口所属显示器的 Space 顺序解析，显示器不可读时回退焦点显示器；越界明确失败并报「Space index out of range」，不夹取。规则层不新增第二套 window→display 推导。
2. `action.slot`：1-based，`insert_at` 到目标 Space 的 Window Chain，越界夹到链尾；Slot Profile 为新槽位补默认比例；只接受 tiling-eligible 窗口。
3. 跨 Space 移动复用现有「平台移动 → `spaces_of_window` 读回确认 → 再提交引擎 membership」；读回前不改引擎状态。目标 Space 未 Known 时只在读回确认后 `ensure_space`。
4. 浮动窗口按浮动迁移（可带 `space`，不可带 `slot`）；平铺窗口按平铺容器迁移。
5. `follow`：默认 `false`；为 `true` 且移动确认后走 ADR-0033 的系统过渡切到目标 Space。
6. 失败分类：目标不存在/越界 → 失败；窗口不可写 → Deferred 并在可写时重试；membership 未确认 → Pending/Deferred；非 tiling-eligible + `slot` → 整条动作失败。绝不 park、绝不隐藏。
7. 有界重试：按 Q9 的裁决设上限；每个 episode 至多一条诊断；终态 `Failed` 后本会话不再重试。
8. Pending 动作跨 Loop 提交前，确认窗口没有被用户移走/切换层；用户操作优先（ADR-0032）。
9. Stand-in：移动前销毁、目标可见 Space 重建（ADR-0024）。
10. `spool status --windows` 暴露 Space/Slot 应用状态与最后错误。

## 验收

- [ ] `space = { id = "3987" }` 让新窗口落到该 Space；`space = { index = 2 }` 复用多屏票 01/02 的 Owner Display 与窗口归属，按窗口所属显示器的第 2 个 Space 落位；规则层没有第二套 window→display 推导。
- [ ] `index` 越界时明确失败并诊断，不落到近似 Space；不切用户当前 Space（`follow = false`）。
- [ ] `slot = 1` 插到链首；超出链长时夹到链尾；`slot` + `floating`/`ignore` 是配置错误。
- [ ] 读回未确认时引擎 membership 不变；读回确认后才提交（用 fake 制造一次未确认）。
- [ ] 窗口最小化/全屏时动作 Deferred；恢复可写后只重试一次并落地；不强制退出全屏。
- [ ] `slot` 作用于非 tiling-eligible 窗口时整条动作失败并诊断，不塞进槽位。
- [ ] 用户在一次 Pending 期间手动移走窗口 → 规则动作放弃，不把窗口拉回。
- [ ] 有 Rule 移动的窗口若正有 Snapshot Proxy，替身在目标可见 Space 重建。
- [ ] `cargo test -p spool-domain`、`-p spool-daemon`、`-p spool-config` 通过；`cargo fmt --all` 已运行。

## 测试范围

- `spool-domain`：`insert_at` 的 1-based 映射与夹取；目标 Space 解析（id/index、越界、回退显示器）。
- `spool-daemon`：scripted desktop + fake `move_windows_to_space`，覆盖移动成功、读回失败、未确认、不可写、用户覆盖、stand-in 重建。
- `spool-testkit`：增加可脚本化的 `spaces_of_window` 时序（先未确认、后确认）与 Space 列表。
- 时序断言：移动发出 → 未确认 → 用户操作 → 后续 tick；只断言终态不算覆盖。

## 真机项

- [ ] `RM-RULES-001`（真实应用的新窗口按规则落到指定 Space/Slot）— `desktop-disruptive`，profile `macos-27, accessibility, gui-session, active_multi_space, window_space_write`
- [ ] 一个失败 case（目标 Space 不存在 / membership 未确认），证明窗口留在原地并留下诊断。
