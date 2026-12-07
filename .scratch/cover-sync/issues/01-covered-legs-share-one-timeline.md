# 01: 覆盖态的两条腿共享同一时间线；Monocle 先放大替身再交接

**需要构建：**
① **交换/重排里只要有一方是替身**：替身的飞行与真实窗口的落位必须**起止同刻**——不能「替身先飞完，然后真实窗口瞬间出现」。
② **替身窗口进入 Monocle**：**替身自己**沿时间线放大到 Monocle 目标矩形，端点再与真实窗口交接（与替身交换移动的逻辑一致）。

**阻塞于：** 无（EUI 抑制已合入 `b42e30e8`）

**状态：** ready-for-agent

**依据：** owner 2026-12-07 真机（原话：交换 Chrome 与 Ghostty 时，替身窗口先飞到接 Ghostty 的位置，然后 Ghostty 瞬间出现在原 Chrome 位置；替身进 Monocle 时应该动画放大到目标位置，再用真实窗口替换）；ADR-0044 §1/§3（四支谓词、身份切换编排队列）、ADR-0046（引擎时间线）、ADR-0021（cover→flight→land 次序）

## 事实（已核实）

- 替身现在也走引擎时间线：`crates/spool-daemon/src/engine_host/frame_animator/stand_in.rs`（票 #155 落地）。
- 落位与交接：`crates/spool-daemon/src/engine_host/transition/host.rs`（landing sink）、`layout/maximize/transition.rs`（`write_transition_kind`，park/unpack 恒 Instant）。
- Monocle 进入：`engine_host/maximize/lifecycle.rs`；票 #164 票 02 之后是「瞬时抬升 → 独立 Animated 放大」。
- EUI 抑制已按时间线粒度落地（`accessibility/enhanced_ui_guard.rs`、`system_window_writer::write_and_verify`）。
- 端点的身份切换队列在 ADR-0044 §3（cover 落位后换真实窗口）。

## 设计（已定）

1. **单一时间线承载整趟过渡**：一趟布局里，覆盖态窗口的飞行与真实窗口的动画**共享同一个 `started_at` 与 `duration`**；真实窗口的落位发生在**该时间线的端点**（与替身落位同刻），而不是「等替身自己的动画完成之后」再排队。若两端原本落在两个不同的完成事件上，把它们的完成归并到同一个 tick（允许 ±1 帧的容差，取时间线的最后一帧）。
2. **Monocle 进入**：若目标是覆盖态，则**以替身为可见面**做放大动画（替身从当前 proxy rect 飞到 Monocle 目标矩形），真实窗口在**被覆盖期间**直接写到 Monocle 目标帧（不可见腿、Instant），端点处交接身份（撤替身、显示真实窗口）。也就是与交换里替身腿完全同一套逻辑，只是终点换成 Monocle 矩形。
3. **不改变**：Monocle 的几何（limits 居中）、park/unpack 恒 Instant、EUI 抑制粒度、`WindowGone` 幸存者动画。
4. 若「两端完成事件归并」需要改 `transition/host.rs` 的落位队列语义，先回报冲突面与候选（A: 归并到时间线端点；B: 给每趟过渡一个显式 deadline tick），由我拍板。

## 验收标准

- [ ] 交换含替身：替身飞行与真实窗口落位的起止 tick **相同**（测试断言两者的开始与完成在同一 tick，或同一 `started_at` + `duration`）
- [ ] Monocle 含替身：替身沿时间线放大到 Monocle 矩形；真实窗口在被覆盖时写入目标帧；端点交接后替身消失、真实窗口在目标矩形（测试断言三条）
- [ ] 普通（无替身）交换与 Monocle 进入的观感与 tick 不变（回归测试）
- [ ] park/unpack 仍 Instant；EUI 抑制仍按时间线（既有测试保持绿）
- [ ] `cargo test --workspace`、`./scripts/check`、`./scripts/test-e2e` 全绿
- [ ] 真机项登记为 `待人工验收`：Chrome↔Ghostty 交换两腿同刻、替身进 Monocle 先放大后交接
