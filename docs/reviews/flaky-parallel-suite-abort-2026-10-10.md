# 并行测试套件偶发 SIGABRT（既有 flaky）

日期：2026-10-10
状态：fixed（2026-10-24）
发现于：日志阶段 2 第一条链（拓扑）提交 `76936c7` 的验证过程

## 现象

`cargo test -p spool` 偶发 SIGABRT（进程自杀）。stderr 先打印：

```
objc[<pid>]: Cannot form weak reference to instance (0x…) of class
SLSWindowManagementFallbackBridge. It is possible that this object was
over-released, or is in the process of deallocation.
```text
```

随后 `error: test failed ... (signal: 6, SIGABRT)`。整个测试进程 abort，没有失败测试名。

## Resolution — 2026-10-24

后续 crash report finally identified the triggering thread, not just the aborting
process. The faulting test was
`platform::notify::tests::a_space_change_still_reports_every_half_it_moves`, and
the active stack was:

```text
objc_storeWeak
SLSWMBridgeDelegate()
SLSWindowManagementClientOperationsEnabled
SLSSpaceGetType
spool::platform::notify::NotifyHandler::notify_handler
```

This invalidated the earlier "no specific test" conclusion. `NotifyHandler::for_test`
used connection `0`, but the Space-current callback still called the real
`SLSSpaceGetType`. Multiple notify tests running in parallel could therefore
race the first lazy initialization of `SLSWindowManagementFallbackBridge`, whose
delegate installation creates an Objective-C weak reference and aborts if the
target is concurrently deallocating. The same production API was also reachable
from both notify callbacks and manager fullscreen queries without a shared gate.

The fix has two parts:

1. `platform::sky_light::space_type` is now the only binding/call site for
   `SLSSpaceGetType`, serialized by one process-wide mutex.
2. `NotifyHandler` accepts an injected space-type query. Production uses the
   serialized wrapper; every notify unit test supplies a fake query and never
   enters real SkyLight or the manager stub.

Verification on the same macOS host:

- `platform::notify::tests::` with `--test-threads=16`: 30/30 runs passed;
- `cargo test -p spool`: 8/8 full runs passed, 1552 passed / 2 ignored each;
- `cargo test --workspace`: 3/3 runs passed.

Raw crash-thread extraction and the stress summary are in
[evidence/flaky-parallel-suite-abort-2026-10-24/](evidence/flaky-parallel-suite-abort-2026-10-24/).

## 实测比率（样本很小，只作参考）

| 运行 | 结果 |
| --- | --- |
| 基线（`ecdcedb`，即拓扑改动之前） | 6 次全绿，0 崩 |
| 带拓扑阶段 2 改动 | 4 次里 1 崩（约 25%） |
| 串行 `--test-threads=1` 带该改动 | 1516 passed / 0 failed |
| `tests::` 单独跑 | 反复全绿 |

样本量不足以给出可靠比率；"25%"只是 4 个样本里的 1 个。

## 已排除

- **不是阶段 2 改动的逻辑错误。** 该改动是纯 Rust（一个 `u32` 计数器 + 一条 tracing
  记录），不碰 AppKit。串行全量 1516 通过；单独跑相关测试模块也全过。
- **不是某个确定的测试配对。** 二分曾"定位"到 `tests::` + `platform::app_launcher`，
  再定位到单测试
  `platform::app_launcher::tests::owned_bundle_check_rejects_an_unrelated_application`。
  但验证这个最小对时**连跑 6 次全过**（默认线程数 + 显式 2/4/10）。在约 25% 的比率下，
  二分会收敛到噪声上——这是本次调试最主要的教训：先测最小对的复现率，再信二分结果。
- **不是我们的代码持有 ObjC 弱引用。** `objc2::rc::Weak` / `Cell<Option<Weak>>` 在
  `src/` 与 `crates/` 均无命中；也没有全局 `Retained` / `OnceLock<Retained>`。

## 判断

`SLSWindowManagementFallbackBridge` 是系统 SkyLight 私有类，不在 `src/` 也不在
`crates/`。崩溃是**并发拆除期**的竞态：多个线程同时析构 ObjC 对象时，一个弱引用落在
正在析构的对象上。串行从不崩，支持这个判断。

`AGENTS.md` 声称"套件自带隔离（每测试独立 Bevy App 与 mock WindowManager、pid+nonce
临时文件、临时 IPC socket），可并行"，这一条在这条路径上不成立。

## 下一步（historical, 2026-10-10）

1. 找出哪个测试真的加载了**真实 SkyLight** 而不是 mock：`src/manager/skylight.rs` 的
   加载点是唯一能创建该对象的路径。同时核对
   `manager::native_space_runtime_tests` 为何被 `#[ignore]`——其注释写明"requires
   macOS 26.4+ private SkyLight runtime"，那正是为避开真实私有运行时而跳过的。
2. 用更少的线程数（例如 `--test-threads=2`）跑全量，看崩溃率是否下降，以确认"并发度"
   是关键变量。
3. 若确认是真实 SkyLight 连接被多线程共享，考虑：把触碰真实 ObjC 的测试串行化，或
   在测试进程内只允许一个线程创建/销毁该桥接对象。

## 影响

标准门禁 `cargo test -p spool` 从"几乎不崩"变成"偶发崩"。根因是既有的，但阶段 2 的
改动（多 2 个测试 + `sample()` 在失败路径上多做的事）把命中率从 0/6 提到约 1/4。

The 2026-10-24 resolution above supersedes the temporary recommendation to use a
serial full suite. Parallel execution is again the normal gate; serial execution
remains only a debugging tool for order-dependent flakes.
