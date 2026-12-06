# 08: 焦点环画在被呈现的那个面（替身窗口上也要播）

**需要构建：** 当焦点落到一个**正被替身窗口呈现**的窗口上（`SnapshotProxy` / park 后的 cover）时，焦点环应该画在**那个替身窗口**的可见矩形上，而不是画在真实窗口的屏外 park 矩形上（现在表现为「环看不见」或「环画在屏幕边缘的怪位置」）。

**阻塞于：** 无（票 05/06/07 与本票文件不重叠）

**状态：** ready-for-agent

**依据：** ADR-0038 2026-06 Amendment（焦点环是 Overlay 瞬态过渡层，几何取「窗口真实外缘」——被替身呈现时，用户看到的外缘就是替身的外缘）；owner 真机反馈（Item #156：「焦点移到替身窗口时，应该在这个替身窗口上播放」）

## 事实（已核实）

- 环的几何来源：`crates/spool-daemon/src/engine_host/focus/ring.rs:152-160`，只用 `self.desktop.window_server_frame(window)`。
- 替身窗口的可见矩形已可查：`StandInPresenter`/`StandinHost` 的 `standin_window_frame(window_id) -> Option<Rect>`（`crates/spool-daemon/src/standin_host/traits.rs:78`，实现 `engine.rs:257`，平台侧 `presenter.stand_in_window_frame`）。
- 被 park 的真实窗口的 `window_server_frame` 是**屏外**矩形（park 位置），所以现在环会画在屏外。
- 环的呈现路径不变：`interaction.play_focus_ring(space, window, frame, corner_radius, &spec)`。

## 验收标准

- [x] 取几何时**先问替身**：`standin_window_frame(window)` 有值就用它（并把它当作「用户此刻看到的面」），否则用 `window_server_frame(window)`；两者都没有则不播（保留现有 fail-closed）
- [x] 圆角：替身面用同一个 `window_corner_radius`（替身与真实窗口同尺寸，圆角不需要另一套）
- [x] Space 归属：仍取**窗口所属 Space**（不是引擎当前 Space），保证多显示器时环落在正确的 Overlay 面板
- [x] 不改变：环永不进 `input_shape`、每 Space 并发上限 8、`active_focus_ring_count`、静止态零可见图层、`focusRing.enabled=false` 不播
- [x] 测试：替身呈现时取替身矩形（host 测试用假 `standin_window_frame` 返回一个可见矩形，断言 `play_focus_ring` 收到的是它而不是 park 帧）；无替身时取 WindowServer 帧；两者都没有时不播；跨 Space 时仍用所属 Space 的面板
- [x] 真机项登记为 `待人工验收`：焦点落到替身窗口（park 的窗口被替身呈现）时环画在替身上；交换/重排过程中环不跳到屏外

## 真机项（待人工验收）

- [ ] 焦点落到替身窗口（park 的窗口被替身呈现）时，环画在替身可见矩形上
- [ ] 交换/重排过程中（替身动画在飞）环不跳到屏外 park 位置

## 实现记录（2026-12-06）

`play_focus_ring_for` 先读 `self.standins.standin_window_frame(window)`，无值再读 `self.desktop.window_server_frame(window)`，两者都无则 `return`（fail-closed）。另有第三支：替身在呈现（`presented_windows()` 含该窗口）但 `standin_window_frame` 读不到（display 读取失败 / proxy 已不在）时不回退到 park 矩形，也不播——那是用户看不见的外缘。平台侧 `SystemStandInPresenter::stand_in_window_frame` 只在替身 `is_shown` 时回答，并返回已翻转为 top-left 全局坐标的 `window().frame()`，与 `window_server_frame` 和 Overlay `engine_layer_frame` 的坐标系一致，故无需二次转换。

飞行期间的矩形：presenter 读的是 proxy window 的 `frame`；AppKit 经 `animator().setFrame_display` 飞行时该属性通常是目标矩形而非当帧矩形，所以「交换在飞时环贴着替身当帧外缘」不由确定性测试保证，列为真机验收项。环是 focus 事件时刻的一次性绘制，不随 tick 追踪。

新增测试（`crates/spool-daemon/src/engine_host/tests/focus/focus_ring.rs`，模块内共 13）：`a_ring_on_a_presented_window_traces_the_stand_in_frame`、`a_ring_without_a_presented_stand_in_uses_the_window_server_frame`、`a_ring_with_neither_a_stand_in_nor_a_window_frame_plays_nothing`、`a_presented_cover_without_a_frame_fact_plays_nothing`、`a_ring_plays_on_the_space_that_owns_the_window`（引擎当前 Space 与窗口所属 Space 不同 + 替身呈现）。
