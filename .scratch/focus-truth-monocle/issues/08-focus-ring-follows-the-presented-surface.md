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

- [ ] 取几何时**先问替身**：`standin_window_frame(window)` 有值就用它（并把它当作「用户此刻看到的面」），否则用 `window_server_frame(window)`；两者都没有则不播（保留现有 fail-closed）
- [ ] 圆角：替身面用同一个 `window_corner_radius`（替身与真实窗口同尺寸，圆角不需要另一套）
- [ ] Space 归属：仍取**窗口所属 Space**（不是引擎当前 Space），保证多显示器时环落在正确的 Overlay 面板
- [ ] 不改变：环永不进 `input_shape`、每 Space 并发上限 8、`active_focus_ring_count`、静止态零可见图层、`focusRing.enabled=false` 不播
- [ ] 测试：替身呈现时取替身矩形（host 测试用假 `standin_window_frame` 返回一个可见矩形，断言 `play_focus_ring` 收到的是它而不是 park 帧）；无替身时取 WindowServer 帧；两者都没有时不播；跨 Space 时仍用所属 Space 的面板
- [ ] 真机项登记为 `待人工验收`：焦点落到替身窗口（park 的窗口被替身呈现）时环画在替身上；交换/重排过程中环不跳到屏外
