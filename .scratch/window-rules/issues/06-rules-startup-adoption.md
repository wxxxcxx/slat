# 06: 窗口规则 —— 启动收编与不可写窗口的边界

Status: ready-for-agent
Blocked by: 04（窗口规则 —— Space 与 Slot 动作、读回提交与有界重试）, 05（窗口规则安全阀 —— 全局开关、explain 与 undo）
Requires: macos-27, accessibility, gui-session, active_multi_space, window_space_write

**解除条件：** spec 的 Q7（startup 收编默认）与 Q16（全屏/最小化）拍板后转 `ready-for-agent`。

**用户可见结果：** 默认升级/重启不会重排已有窗口；用户显式打开 `windowRules.adoptExisting` 后，启动时可见的已有窗口会被规则收编一次；全屏/最小化窗口只在变为可写后才被处理，规则不会退出全屏或唤醒窗口。

**依据：** spec 的「时机与 Decision 生命周期」「失败、重试与降级」；ADR-0032、ADR-0034（非显示 Space 没有 current AX 事实）。

**共享前置（不重复造票）：** 已有窗口/新窗口的 live Space 归属与「窗口属于哪块屏」由多屏 spec §2.1–§2.2 与多屏票 02 定义；本票只决定「是否对启动时已存在的窗口求值规则」，不重写归属推导，也不搬非显示 Space 的窗口。

## 要做的

1. `windowRules.adoptExisting`：默认 `false`。为 `true` 时，daemon 启动并完成首轮快照后，对**当前可见**的已纳管窗口求值一次规则；已经存在的 Decision 不重放。
2. 明确边界：非显示 Space 的窗口没有 current AX 事实（ADR-0034），因此不会被启动收编；在诊断/文档里说明，不猜 Space、不用 retained 事实匹配。
3. 不可写窗口（全屏、最小化、隐藏）：匹配可以发生（用于 `ignore`/`floating` 判断），但 `space`/`slot` 动作 Deferred；窗口恢复可写后只重试一次。
4. 永不强制退出全屏、永不唤醒最小化窗口、永不改变隐藏状态来「凑」规则。
5. 收编窗口的规则移动同样走读回提交、有界重试与用户覆盖保护；不得在启动阶段 park/hide 窗口。
6. `spool status --windows`/`explain` 标出「启动收编」与「不可写延迟」的来源，便于区分新窗口与已有窗口。

## 验收

- [ ] 默认 `adoptExisting = false`：启动前已存在的窗口不被规则移动/忽略；只有启动后新出现的窗口被裁决。
- [ ] `adoptExisting = true`：启动时可见的匹配窗口被收编一次；结果与「该窗口是新窗口」时一致。
- [ ] 非显示 Space 的窗口不被收编，且诊断/文档说明原因。
- [ ] 全屏窗口匹配到 `space` 规则时 Deferred，不退出全屏；退出全屏变为可写后重试一次并落地。
- [ ] 最小化窗口匹配到 `space` 规则时 Deferred，不被唤醒；恢复后重试一次。
- [ ] 用户在全屏/最小化期间手动操作窗口 → 规则放弃，不覆盖用户结果。
- [ ] `spool status --windows`/`explain` 能区分「启动收编」与「新窗口」。
- [ ] `cargo test -p spool-daemon`、`-p spool-domain` 通过；`cargo fmt --all` 已运行。

## 测试范围

- `spool-daemon`：scripted desktop 覆盖启动时已有可见窗口、非显示 Space 窗口、全屏/最小化窗口、恢复后重试、用户覆盖。
- `spool-testkit`：可按 Space 可见性过滤窗口事实；可脚本化「启动快照 → 收编 → 后续 tick」。
- 时序断言：启动 → 收编 → 用户操作；不可写 → 可写 → 重试。只断言终态不算覆盖。

## 真机项

- [ ] `RM-RULES-005`（`adoptExisting` 与不可写窗口的延迟/恢复）— `desktop-disruptive`，profile `macos-27, accessibility, gui-session, active_multi_space, window_space_write`
