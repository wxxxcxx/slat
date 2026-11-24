# 03: 两个实时焦点 reader 共用一个保留槽位时必须按取得时刻排序

Status: ready-for-agent
Blocked by: none
Requires: none

**用户可见结果：** 应用激活的瞬间，焦点气泡不会再偶尔翻回上一个应用——包括 `AXFocusedWindowChanged`
触发的后台焦点刷新与 `ApplicationActivated` 的即时读取几乎同时发生的情况。

**依据：** ADR-0032 约束 1（来源 + 取得时刻）；审计 V4。`note_live_focused`
（`crates/spool-platform/src/window_snapshot.rs:356`）与 `refresh_focused`（`:454`）都无条件覆盖
`recent_focused`。`refresh_focused` 在锁外先做 AX 读，再拿锁写，较慢的旧读取可以后写。快照发布
路径有 `invalidation_epoch` 保护（`:243`），focused-only 路径没有。

## 要做的

1. 在**发起 AX 读之前**取一个单调序列号（或复用现有 epoch；不要用锁内时间戳——那只能证明写入
   顺序，不能证明读取顺序）。
2. `note_live_focused` 与 `refresh_focused` 走同一条写回路径，只接受序列号不小于当前值的写入；
   被拒绝的旧结果直接丢弃（保留现有事实），不要补写。
3. 保留现有语义：读失败（`Err`）不改变保留事实；`Ok(None)` 仍然清空。
4. 不改变端口签名，不把序列号暴露到 `spool-domain`。

## 验收

- [ ] 顺序：先发起"旧读"、再完成"新读"并写入、最后写入"旧读"结果 → 保留事实仍是新读的窗口。
- [ ] 逆序（新读后写）仍然胜出。
- [ ] 读失败不改变保留事实；`Ok(None)` 清空。
- [ ] `a_live_focus_read_replaces_the_retained_fact_while_a_generation_is_pending` 仍通过。
- [ ] `cargo test -p spool-platform` 通过。

## 测试范围

- `crates/spool-platform/src/window_snapshot.rs` 的 `#[cfg(test)]` 模块：直接驱动
  `SnapshotCacheState`，注入两个带序列号的写回，断言后写旧值被拒绝。需要把序列号作为
  `replace_recent_focused` 的参数，测试才能在同一线程构造"旧读后写"。
- 不需要并发线程；用显式序列号表达时序即可，避免 flaky。
- 若选择复用 invalidation epoch，需要一个"两者同代但读序相反"的用例。

## 真机项（待人工验收）

- [ ] `RM-FOCUS-001`（焦点、焦点气泡、floating layer）— 待人工验收
