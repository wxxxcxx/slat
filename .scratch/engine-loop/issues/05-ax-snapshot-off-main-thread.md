# 05: 将窗口与 AX 读取移出 Engine Loop 主线程

Status: resolved

Blocked by: none

Requires: none

Type: bug

## 需要构建

Engine Loop 的对账、热键、指针和 RPC 共用 AppKit 主线程。窗口事实读取不再在主线程同步枚举 CG/AX；读取层由后台线程维护带代际和时间戳的窗口快照，主线程只读取缓存。单元素 AX messaging timeout 保持 500ms，超时不在同一轮重试；写窗口后主动使快照失效，下一次 dirty reconcile 等待后台刷新完成后读取一致快照。

## 观察与测量

2026-11-22 在本工作树临时给 `SystemDesktop::windows`、`live_windows`、`window_elements` 和 `locate_window` 加计时，运行一次真实 `target/debug/spool status`：

- 一轮 `windows` 的 AX 部分耗时 `75.056ms`，包含 11 个候选窗口、5 个应用 PID。
- 4 个应用分别耗时 `9.126ms`、`13.505ms`、`21.587ms`、`22.234ms`。
- 另一个进程在 `7.655ms` 返回 `AXError::CannotComplete`，不是 250ms 超时上限触发。
- `live_windows` 的逐窗 `locate_window` 在可读时约 `0.285–0.616ms`，但此前读取失败会让整条主线程路径承担等待与错误放大。

测量后已撤销临时日志，不把一次性 instrumentation 留在 runtime。

## 方案

- **后台快照缓存（`crates/spool-platform/src/window_snapshot.rs`）**：`SystemDesktop` 共享进程级 `WindowSnapshotCache`（`OnceLock` + `"spool-ax-window-snapshot"` 后台单写者线程，`Mutex + Condvar` 协调）。`WindowSnapshot` 记录 `captured_at`、`request_id`、`invalidation_epoch`、CG 窗口列表与索引、`facts_by_window`、逐窗 `errors_by_window`、逐进程 `errors_by_pid`、`hidden_by_pid` 与 `focused`。后台线程是 CG 窗口列表、每应用 `AXWindows`、窗口 ID、AX facts、focused window 与 hidden 状态的唯一常态化枚举者；`SystemDesktop::new()` 异步触发初次预热而不阻塞 daemon `accept_loop` 启动。
- **主线程 O(1) 读缓存（`crates/spool-platform/src/system_desktop.rs`）**：`windows`、`live_window(s)`、`size_limits`、`focused_window` 与 `window_ids_at` 只从 `WindowSnapshotCache` 查找和过滤，不直接发起 CG/AX 窗口枚举；逐窗 `read_facts` 失败记录在 `errors_by_window` 并在读取端口上返错，避免瞬态超时把窗口误判为不可写而踢出管理树。
- **Loop 间等待与轮内固定（`crates/spool-daemon/src/engine_host/reconcile.rs`、`engine_host.rs`、`startup.rs`、`crates/spool-domain/src/reconcile.rs`）**：
  - `EngineHost::on_tick` 先调用非阻塞 `prepare_window_snapshot()`：若后台已有未消费且未失效的新快照，则把该 `Arc<WindowSnapshot>` 固定到当前线程作用域（`ACTIVE_RECONCILE_SNAPSHOT`）并返回 `true`；否则异步请求刷新、用 `ReconcileScheduler::requeue_for_tick` 保留 `DirtyMark`（不重复累加 `dirty_reason_counts`）并立即返回，把等待放到 Loop 之间，不阻塞热键、指针或 RPC 入队。
  - 在 `prepare` / `ensure` → `commit` 区间内，当前线程的 `reconcile_membership`、写入 `size_limits`、`check_and_update_focus` 与 `present_focus_backdrop` 共享该固定快照，避免写窗口 A 后同轮内后续读被立即阻塞；轮末 `commit_window_snapshot()` 立即解除固定并消费该代际，后台线程（如 `snapshot_worker`）及其他 callers 随即遵守最新 invalidation。
  - `request_reconcile`、`retile_and_apply`、`move_container_to_space`、`rescue`、`graceful_restore` 与 `spool status` 的 `collect_local` 通过 `ensure_window_snapshot()` 在缓存刚失效或预热时短等待后台刷新（上限 750ms），正常命中时仍为 O(1)。
- **主动失效语义（`system_window_writer.rs`、`system_desktop.rs`、`system_event_sources.rs`、`system_observation.rs`）**：写 window frame（`place` / `place_interactive`）、focus/raise/minimize、application hidden、Space move/switch、系统 workspace/display 事件以及 AX observation 事件都会提升 `latest_invalidation` 并立即调度后台刷新；正在进行的旧代际抓取在发布时会被 `publish()` 丢弃并通过 `abandon_stale_refresh()` 以新代际重抓。非固定作用域下读取已失效快照返回 `ReadError::Unavailable`，不返回陈旧几何。
- **后台 AX 观察线程（`crates/spool-platform/src/system_observation.rs`）**：`SystemWindowObserver` 将 `AXObserverCreate`、`CFRunLoopAddSource`、初始 `register_windows` 枚举与 `AXObserverAddNotification` 全部移到专用后台 `CFRunLoop` 线程（`"spool-ax-observer"`，由 `CFRunLoopSource` 唤醒，`Drop` 时停止并 `join`）。主线程 `tracked_pids` 记录已观测 PID，每次 reconcile 的 `observe_applications` 对已观测应用 O(1) 跳过，不再重复枚举 `AXWindows`；后台 AX 回调先失效快照，再把 `WindowFactChange` 经 `mpsc` + `dispatch_async_to_main` 投递给主线程 `on_change` 回调。
- **Timeout 语义（`crates/spool-platform/src/accessibility.rs`）**：AX 单元素 messaging timeout 固定为 `0.5s`（`500ms`）；`AXError::CannotComplete` 直接映射为 `ReadError::Timeout`，不在同一轮 sleep/retry，由下一次 refresh 自然重试。

## 取舍

- **后台单写者完整快照 + 主线程缓存读 vs 在主线程分片单次 `live_window`**：实现边界更简单，快照原子发布，彻底避免任何单个 AX 调用直接阻塞 Engine Loop 输入；代价是窗口事件到布局更新可能多等一个 Engine Loop + 一次后台枚举。
- **主动失效即触发刷新 vs 惰性等到下次 `prepare()`**：写操作或事件到来后立即调度后台刷新，多出少量后台枚举，但保证 `snapshot_worker`、`spool status` 与紧随其后的 `request_reconcile` 无需额外等到下次 `on_tick` 就能读到新快照。
- **Reconcile 轮内线程级固定 vs 全程共享全局失效**：若写窗口 A 后同轮后续读立刻返回 `Unavailable`，会造成多屏对账与 `check_and_update_focus` 在同轮自我失败；线程级固定只在单次 `sync_visible_spaces` / `restore` 周期内生效，`commit` 即释放且不影响 `snapshot_worker` 线程感知失效。
- **显式同步命令 `ensure_window_snapshot` 短等待 vs 返回 `Queued`**：在缓存未失效时仍为 O(1)，仅在刚被写操作失效时等待后台完成（上限 750ms），从而维持手动 `reconcile` 在 gate 开放时返回 `"ran"` 的协议契约，同时保持 60Hz `on_tick` 绝不阻塞。
- **保持 500ms timeout 且不同轮重试 vs 抬高 timeout 或同轮 sleep/retry**：测量显示失败可很快返回 `CannotComplete`，延长或同轮重试只会扩大阻塞；单窗失败通过 `errors_by_window` 保留诊断并跳过本轮更新，由下次刷新自然恢复。
- **单写者后台刷新 vs 按读取请求各自起任务**：避免无序并发 AX 调用与竞态，保证每代快照内部一致且可按 `invalidation_epoch` 原子丢弃/发布。

## 验收

- [x] 主线程 `WindowReading` 路径不再直接调用 CG/AX 窗口枚举，后台快照是唯一来源。
- [x] 快照具备时间戳、请求代际和 invalidation epoch；过期快照不可作为当前事实读取。
- [x] dirty reconcile 在快照刷新完成前不消费事实，且不会因等待而阻塞 Engine Loop 输入处理。
- [x] 窗口写操作和 observation 事件主动失效快照。
- [x] AX timeout 为 500ms，`CannotComplete` 不在同一轮重试。
- [x] 单元测试覆盖快照发布、消费、失效、刷新代际与 timeout 映射。
- [x] `cargo test --workspace`、`swift test`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` 通过；真机 AX 行为待用户明确指定后验收。

## Answer

已完成将窗口与 AX 枚举移出 Engine Loop 主线程的完整实现与非真机全量验证：

1. **后台快照缓存与线程模型（`crates/spool-platform/src/window_snapshot.rs`、`system_desktop.rs`）**：`WindowSnapshotCache` 由 `"spool-ax-window-snapshot"` 后台线程串行抓取 CG 列表、逐应用 `AXWindows`、逐窗 `AXWindowFacts`/`errors_by_window`、hidden 与 `focused_window`，发布带 `captured_at`、`request_id` 与 `invalidation_epoch` 的 `WindowSnapshot`。`SystemDesktop::new()` 异步触发预热，不阻塞 daemon 启动；`SystemDesktop` 的 `WindowReading` 接口全部改为读取缓存。
2. **主动失效与轮内固定语义（`system_window_writer.rs`、`system_desktop.rs`、`system_event_sources.rs`、`system_observation.rs`）**：窗口写操作、`set_application_hidden`、`move_windows_to_space`、`switch_space`、系统事件与 AX 通知均会递增 `latest_invalidation` 并调度刷新，抓取中失效会丢弃旧结果并重抓。`EngineHost::on_tick` 通过 `prepare_window_snapshot()` + `ReconcileScheduler::requeue_for_tick()` 在 Loop 间非阻塞等待；同步命令、恢复路径与 `spool status` 通过 `ensure_window_snapshot()` 对齐有效快照；轮内固定在 `commit_window_snapshot()` 时释放。
3. **后台 AX 观察与 timeout 语义（`system_observation.rs`、`accessibility.rs`）**：`SystemWindowObserver` 的 `AXObserver` 生命周期、初始窗口枚举与通知注册迁移到专用 `"spool-ax-observer"` 后台 `CFRunLoop`，主线程只按 `tracked_pids` 跳过已观测应用并在主线程接收投递的 `WindowFactChange`；`MESSAGING_TIMEOUT_SECONDS` 为 `0.5`（500ms），`AXError::CannotComplete` 直接映射为 `ReadError::Timeout`，不同轮重试。
4. **确定性与契约验证（均于最后一次代码改动后通过）**：
   - `cargo test --workspace`：PASS（全部 workspace crates 共 490 项通过，0 失败；含 `window_snapshot`、`system_observation`、`accessibility`、`reconcile` 与 `engine_host` 新增单测，以及 `lifecycle_process` 进程级测试；日志 `/tmp/spool-cargo.log`）。
   - `swift test --package-path .`：PASS（3 suites / 15 tests；日志 `/tmp/spool-swift.log`）。
   - `./scripts/check`：PASS（`cargo fmt --check`、`cargo clippy --all-targets -D warnings`、`check-workspace`、`check-ledger`、`check-ipc-schema`、`check-doc-contracts`、hook tests 全通过）。
   - `./scripts/test-fast`：PASS（日志 `/tmp/spool-test-fast.log`）。
   - `./scripts/test-contract`：PASS（日志 `/tmp/spool-test-contract.log`）。
   - `./scripts/test-e2e`：PASS（全部 22 项 Rust UDS/CLI 与 staged Swift App E2E 通过；日志 `/tmp/spool-test-e2e.log`）。
   - `./scripts/build`：PASS（产出于 `.build/product/`；日志 `/tmp/spool-build.log`）。
   - **真机边界**：按本轮要求排除 `./scripts/test-system` 与 `./scripts/real-machine-regression`，未声明真机 AX 行为通过。

## Comments

- 2026-11-22：用户确认采用后台窗口/AX 枚举与缓存，不再通过提高阈值或同轮重试规避超时。本票 runtime 实现与确定性验证完成后，真机行为保持待验收。
- 2026-11-22：本轮收尾按排除真机套件要求将 `Requires:` 收窄为 `none` 以闭环确定性与契约检查；真实 macOS AX/WindowServer 行为待后续单独跑 `./scripts/test-system` 与 `./scripts/real-machine-regression` 验收。
