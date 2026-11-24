# 04: 控制宽限期内被跳过的替身 resize 不得上报为成功

Status: resolved
Blocked by: none
Requires: none

**用户可见结果：** 在替身上按关闭/最小化后，如果替身矩形或目标比例在宽限期内变了，重新出现的
画面仍是正确比例；不会再出现"画面被拉伸、而且再也不修正"的替身。

**依据：** ADR-0032 约束 3；审计 V6。`ManagedStandIns::drain_events` 在 `control_grace` 命中时
对 `ResizeRequest` 返回 `Ok(())` 而不 park（`crates/spool-daemon/src/standin_host.rs:239`），
`finish_resize` 因此把 `resized_ratio` 记为已达成（`crates/spool-daemon/src/snapshot_worker.rs:146`），
本 generation 内不再请求 resize。

## 要做的

1. 给 `SnapshotRuntime::resize_completed` 的结果类型增加"未执行（deferred）"分支，或增加一个
   独立方法；不要用 `Ok(())` 表示跳过。
2. worker 收到 deferred 时：保留 `resize_requested = false` 与旧的 `resized_ratio`，并把这次
   resize 记成"未完成"，使宽限期结束后的下一次 tick 能重新发出 `ResizeRequest`。
3. 重复发起的入口只能是既有的 tick / reconcile（宽限期结束时已经 `mark_dirty(ControlActionGrace)`），
   不新增定时器。
4. 宽限期结束后若替身已被 dismiss（控制动作成功），这次 deferred resize 随 generation 一起作废，
   不要唤醒已销毁的替身。

## 验收

- [x] 宽限期内收到 `ResizeRequest`：不调用 `park_interactive`，不写 `resized_ratio`，并记录一次
      可诊断的 "deferred" 结果。
- [x] 宽限期结束后同一个替身会再次收到 `ResizeRequest`（同 generation 或新 generation 均可），
      最终抓取的 `resized_ratio == target_aspect_ratio`。
- [x] 宽限期内替身被 dismiss：不产生任何后续 resize 写入，也没有 panic。
- [x] 正常路径（无宽限期）行为不变：`resize_requests_are_written_on_the_calling_engine_loop_thread`
      仍通过。
- [x] `cargo test -p spool-daemon` 通过。

## 测试范围

- `crates/spool-daemon/src/standin_host.rs` 的 `#[cfg(test)]` 模块：新增 grace + ResizeRequest
  用例，断言 `resize_completed` 的载荷不是成功、`resized_ratio` 未被写、宽限期清除后再次请求。
- `crates/spool-daemon/src/engine_host/tests.rs`：新增一条从控制按钮到宽限期结束的整链用例
  （fake `SnapshotRuntime` 记录事件）。
- 不要通过修改 `control_grace_timeout()` 的时长来测试；用显式 `deadline` 或可注入时钟。

## 真机项（待人工验收）

- [ ] `RM-CAPTURE-001`（ScreenCaptureKit 与替身生命周期）— 待人工验收

## Answer

控制宽限期内的 `ResizeRequest` 现在回一个 `Deferred` 完成态，worker 不写 `resized_ratio`、不立刻抓取，
下一次既有 refresh tick 重新发请求；跳过不再被计为成功。

- `crates/spool-daemon/src/snapshot_worker.rs`：新增 `ResizeCompletion { Completed, Deferred,
  Refused(String) }` 取代 `Result<(), String>`，贯穿 `SnapshotCommand`/`ThreadedSnapshotWorker`。
  `finish_resize` 的 `Deferred` 分支清 `resize_requested`、保留旧 `resized_ratio`、直接返回
  `None`（不抓取），并每个连发延后周期只记一条 `Info` 诊断（`deferred_reported`），避免宽限期跨多个
  refresh 时刷屏；`Completed`/`Refused` 保持原有语义（`Refused` 仍先记 `resized_ratio` 再抓取，
  与旧 `Err` 等价，属既有行为）。`resize_requested == false` + 旧比值让下一次
  `refresh_target` 的 `needs_resize && !resize_requested` 重新发出请求，没有新增定时器。
- `crates/spool-daemon/src/standin_host.rs`：`SnapshotRuntime::resize_completed` 改收
  `ResizeCompletion`；`drain_events` 在 `control_grace` 命中时回 `Deferred` 且不调用
  `park_interactive`，其它情况按写入结果映射 `Completed`/`Refused`。dismiss 会
  `unregister_snapshot` 递增 generation 并移除 `snapshot_targets`，旧 generation 的延后结果被既有
  三重过滤丢弃，不会唤醒已销毁的替身。
- `crates/spool-daemon/src/engine_host/standin_controls.rs`：新增 `#[cfg(test)]`
  `set_standin_control_grace_deadline`，测试用显式 deadline 而不是改 `control_grace_timeout()`。

测试：

- `snapshot_worker.rs`：`a_deferred_resize_keeps_the_old_ratio_and_asks_again_on_the_next_refresh`
  —— deferred 不抓取、`resized_ratio` 不变、下一次 refresh 重发、之后 `Completed` 才写入
  `resized_ratio == 2.0`；同一延后周期只留一条诊断。既有 `finish_resize` 用例改用 `Completed`。
- `standin_host.rs`：`a_resize_request_during_a_control_actions_grace_is_deferred_and_retried_afterwards`
  —— 宽限期内不写帧、回 `Deferred`；清宽限后同 generation 的请求被写入并回 `Completed`。
  `a_deferred_resize_never_wakes_a_dismissed_standin` —— dismiss 后旧 generation 不再产生写入或完成。
- `engine_host/tests.rs`：
  `a_resize_deferred_by_a_control_action_grace_is_written_once_the_grace_ends` —— 从 minimize
  控制按钮（真实 `ManagedStandIns` + fake `SnapshotRuntime`）穿过宽限期读取 `Deferred`，宽限结束后
  同一替身的 resize 到达平台 writer 并回 `Completed`。用例直接跑 `on_tick` 用的
  `expire_standin_control_actions` + `drain_events` 两步，避免无关 reconcile 把这个非 Snapshot Proxy
  的 fixture 替身 dismiss 掉。

结果：`cargo test -p spool-daemon` 366 passed；`cargo fmt --all` 已运行。`RM-CAPTURE-001` 未执行，
保持 `待人工验收`。

**残留（不在本票范围）**：`Refused`（park 写入被平台拒绝）仍把 `resized_ratio` 记为已达成并立即抓取，
即"写入被拒仍算到位"，与 ADR-0032 约束 3 的字面要求冲突；本票按"正常路径行为不变"保留，建议另开一票。
