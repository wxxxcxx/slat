# 03: 两个实时焦点 reader 共用一个保留槽位时必须按取得时刻排序

Status: resolved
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

- [x] 顺序：先发起"旧读"、再完成"新读"并写入、最后写入"旧读"结果 → 保留事实仍是新读的窗口。
- [x] 逆序（新读后写）仍然胜出。
- [x] 读失败不改变保留事实；`Ok(None)` 清空。
- [x] `a_live_focus_read_replaces_the_retained_fact_while_a_generation_is_pending` 仍通过。
- [x] `cargo test -p spool-platform` 通过。

## 测试范围

- `crates/spool-platform/src/window_snapshot.rs` 的 `#[cfg(test)]` 模块：直接驱动
  `SnapshotCacheState`，注入两个带序列号的写回，断言后写旧值被拒绝。需要把序列号作为
  `replace_recent_focused` 的参数，测试才能在同一线程构造"旧读后写"。
- 不需要并发线程；用显式序列号表达时序即可，避免 flaky。
- 若选择复用 invalidation epoch，需要一个"两者同代但读序相反"的用例。

## 真机项（待人工验收）

- [ ] `RM-FOCUS-001`（焦点、焦点气泡、floating layer）— 待人工验收

## Answer

两个 live 焦点 reader 现在共用一个按"读发起时刻"排序的序列号，较旧的读取晚到也不能覆盖较新的保留事实。

- `crates/spool-platform/src/window_snapshot.rs`：`SnapshotCacheState` 新增 `next_focus_read_seq` /
  `adopted_focus_read_seq`。`reserve_focus_read_seq()` 在 **AX 读之前**发号（锁内只证明写入顺序，
  所以号必须在读前取）；`replace_recent_focused(focused, seq)` 只在 `seq >= adopted_focus_read_seq`
  时写入，旧结果直接丢弃、不改保留事实，也不补写。`note_live_focused` 与 `refresh_focused` 都走
  这条写回路径：前者由调用方传入读前取好的号，后者在 `capture_focused()` 之前取号。
- `replace_focused` 保留原有语义：`Err` 不改变保留事实（不推进已采纳序列），`Ok(None)` 在号不旧时
  清空。
- `crates/spool-platform/src/system_desktop.rs`：`focused_window_now` 在
  `focused_live_window()` 之前 `reserve_focus_read_seq()`，失败时号被消耗但不写回。
- 端口签名未改，序列号只存在于 `spool-platform` 内部（`pub(crate)`），未进入 `spool-domain`。

测试（`window_snapshot.rs` 的 `#[cfg(test)]` 模块，显式序列号，无线程，先红后绿）：

- `an_older_focus_read_cannot_replace_a_newer_retained_fact`：先取旧号、再取新号，新读先写入，
  旧读后写入 → 保留事实仍是新读窗口。
- `a_newer_focus_read_replaces_the_retained_fact`：按发起顺序完成时，后发起的读取胜出。
- `an_older_empty_focus_read_cannot_clear_a_newer_retained_fact`：过期的 `Ok(None)` 不清空；
  不旧于保留事实的空读仍清空。
- `a_live_focus_read_replaces_the_retained_fact_while_a_generation_is_pending`：改为传读前序列号，
  继续通过。
- `focused_fact_refresh_*` 三条既有用例同步改为带序列号。

结果：`cargo test -p spool-platform` 145 passed（105 lib + 40 probe），
`cargo test -p spool-domain` 225 passed，`cargo test -p spool-daemon` 362 passed；
`cargo fmt --all` 已运行。`RM-FOCUS-001` 未执行，保持 `待人工验收`。

**残留（不在本票范围）**：快照发布路径 `publish` 仍是 `recent_focused` 的第三个写入者，只有
`invalidation_epoch` 保护，不参与这次的读序列。若一次 capture 的焦点读早于实时读、publish 却晚于
它，仍可能把焦点翻回旧应用——审计 V4 把发布路径视为已由 epoch 保护而未纳入本票，建议另开一票。

## Comments

- 评审（w-code-review）规范轴提出 `Err(_)` 无诊断。该分支在本票之前就是静默的
  （原 `Err(_) => {}`），且 `spool-platform` 没有诊断设施（诊断在 `spool-daemon`）；本票按票面
  「保留现有语义」只保证不改变保留事实，诊断豁免记录于此。
- 评审规格轴确认票面 4 条与验收 5 条逐条满足，端口签名未变；`publish` 残留已记入 Answer。
