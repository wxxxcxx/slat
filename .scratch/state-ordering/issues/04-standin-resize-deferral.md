# 04: 控制宽限期内被跳过的替身 resize 不得上报为成功

Status: ready-for-agent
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

- [ ] 宽限期内收到 `ResizeRequest`：不调用 `park_interactive`，不写 `resized_ratio`，并记录一次
      可诊断的 "deferred" 结果。
- [ ] 宽限期结束后同一个替身会再次收到 `ResizeRequest`（同 generation 或新 generation 均可），
      最终抓取的 `resized_ratio == target_aspect_ratio`。
- [ ] 宽限期内替身被 dismiss：不产生任何后续 resize 写入，也没有 panic。
- [ ] 正常路径（无宽限期）行为不变：`resize_requests_are_written_on_the_calling_engine_loop_thread`
      仍通过。
- [ ] `cargo test -p spool-daemon` 通过。

## 测试范围

- `crates/spool-daemon/src/standin_host.rs` 的 `#[cfg(test)]` 模块：新增 grace + ResizeRequest
  用例，断言 `resize_completed` 的载荷不是成功、`resized_ratio` 未被写、宽限期清除后再次请求。
- `crates/spool-daemon/src/engine_host/tests.rs`：新增一条从控制按钮到宽限期结束的整链用例
  （fake `SnapshotRuntime` 记录事件）。
- 不要通过修改 `control_grace_timeout()` 的时长来测试；用显式 `deadline` 或可注入时钟。

## 真机项（待人工验收）

- [ ] `RM-CAPTURE-001`（ScreenCaptureKit 与替身生命周期）— 待人工验收
