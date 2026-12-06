# 07: 替身窗口过渡并入引擎逐帧时间线

**需要构建：** 拖分割线、交换、重排时，同一接缝两侧的**真实窗口**与**替身窗口**用同一套节奏过渡：同一 tick 开始、同一时长、同一缓动、同一时刻结束；不再出现「真实窗口走引擎时间线、替身窗口走 AppKit 原生动画」两套节奏。

**阻塞于：** 无（逐帧引擎与降级已合入 main）

**状态：** in-progress（WIP 分支 `wxxxcxx/impl-155-standin-timeline`，已 rebase 到 main，提交 `82246ed3`）

## 接手现状（2026-12-06，协调者接管）

- 27 个文件改动已落盘并 rebase 到 main：`frame_animator/stand_in.rs` 新增、`system_standin/{port,presenter,types}.rs` 大幅简化（AppKit 动画已移除）、`transition/host.rs` 与 8 个 transition 测试文件、`tests/support/standins.rs` 与 tracer 已改。
- `cargo build -p spool-daemon` 干净。
- **已知卡点（这是上一轮 2 小时零产出的真因）**：`cargo test -p spool-daemon` **挂起**，单线程跑到
  `engine_host::tests::handle::handle_presentation::a_split_handle_drag_leaves_transitions_outside_its_cascade_running`
  就停住不动——该测试仍在等「动画完成」，而动画已改由时间线推进。

**依据：** ADR-0046（引擎自持时间线逐帧写真实窗口）；ADR-0044 §2（替身动画走 AppKit 原生——**本票修订它**）；owner 真机反馈（Item #155）

## 背景（owner 原话）

「A 的 1 到 5 对于真实窗口都没问题。但是替身窗口的动画好像没有走这条路径。导致替身窗口的动画和这种真实窗口的动画感觉没那么同步。比如说，我拖动一个分隔线，分隔里面有真实窗口和替身窗口。替身窗口的过渡和真实窗口的感觉完全不一样，我希望能够把它们统一起来。」

## 设计判断（已定，实现照此走）

替身窗口是 **spool 自己进程里的 `NSWindow`**，不是别人的窗口，所以它不需要 AX：同一时间线里对替身直接写 frame（`setFrame`）即可，零跨进程成本，而且比 AppKit 原生动画更容易与真实窗口对齐。**「统一」的实现含义是「同一个时间线驱动两条写入路径」**：

- 真实窗口 → 既有逐帧 AX 写（`write_axes` / `frame_write_*` 预算）；
- 替身窗口 → 同一 tick 内 `StandInPresenter::present` 式的直接 frame 写，**不再启动 AppKit 动画**（不用 `NSAnimationContext`/`animator()`）；
- 两者共享：同一个 `now`、同一 `FrameAnimationSpec`（时长/缓动/档位/预算）、同一个结束核对与同一套打断。

## 验收标准

- [ ] 替身窗口的在飞过渡由引擎时间线推进：每 tick 直接写 frame，**不再调用 AppKit 隐式动画**（实现里要能指出：替身路径不再设置 `animationDuration`、不再用 `animator()`）
- [ ] 同一布局趟里真实窗口与替身窗口共用同一个 tick `now` 与同一 spec；同一次过渡内两者帧数与起止时刻一致（确定性测试断言同一 tick 序列里两条写入同时出现）
- [ ] 替身仍保留既有身份语义（`ParkedRealWindow` / `SnapshotProxy` / 端点换身份）：本票只改「过渡怎么动」，不改「谁替谁、何时换」
- [ ] 打断与降级同样适用于替身（拖拽开始、窗口消失、tiling 关闭、交接、写失败/钳制 → 停止并落位）
- [ ] 每 tick 的写预算把替身写入也算进去（避免真实 AX 写与替身写在同 tick 超预算）
- [ ] 测试：同 tick 双写（真实 + 替身各一条）、帧数与起止一致、打断停止、预算跨两类共享、`windowFrameAnimation=false` 时两者都瞬时
- [ ] ADR-0046 追加 Amendment：替身路径从「AppKit 原生动画」并入「引擎时间线直接写 frame」，并注明 ADR-0044 §2 的哪一句被取代
- [ ] 真机项登记为 `待人工验收`：拖分割线时接缝两侧真实窗口与替身窗口节奏一致；交换/重排里替身不早不晚
